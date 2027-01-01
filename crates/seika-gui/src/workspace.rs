use crate::app::hardware::Kind;
use crate::app::local_files::ButtonTarget;
use crate::app::motion::FoldDialog;
#[path = "chat_ui.rs"]
mod chat_ui;
#[path = "device_ui.rs"]
mod device_ui;
use crate::metrics::Metric;
use std::sync::atomic::Ordering;

use chrono::{DateTime, Datelike, Local, Utc};
use gpui::prelude::FluentBuilder;
use gpui::{
    BorderStyle, Bounds, ClipboardItem, Context, Edges, Hsla, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ObjectFit, ParentElement, PathBuilder, ScrollEvent, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, canvas, div, fill, img, point, px, quad, rgb,
    size,
};
use seika_core::config::{LanguagePref, ThemePref};
use seika_core::models::{ChatSummary, GroupVote};
use seika_media::ScreenQualityPreset;
use seika_media::rtc::{ScreenAudioTarget, ScreenShareMode};

use crate::app::call_window;
use crate::app::{
    ActiveField, ActiveModal, AvatarImage, CallPopover, ColorTarget, ConfirmAction,
    InlineEditField, RenderedVideoTile, SeikaApp, SettingsDropdown, SettingsTab, SliderKind,
};
use crate::theme::{Palette, avatar_color_for, hsv_to_rgb_u32, on_fill, readable_tint};

const FEED_WIDTH: f32 = 945.;

fn chat_search_layout(width: f32, bot: bool) -> (f32, bool) {
    let compact = width < 500.;
    let buttons = if bot { 1. } else { 2. };
    let available = (width
        - if compact {
            20. + buttons * 40.
        } else {
            43. + buttons * 53.
        })
    .max(0.);
    // The title can yield its space to the search box, never to the detriment of the call control.
    let identity = if compact { 136. } else { 188. };
    if available < identity + 105. {
        (available.min(244.), false)
    } else {
        ((available - identity).min(244.), true)
    }
}

const CALL_PADDING: f32 = 16.;
const HEADER_GAP: f32 = 8.;
const CARD_GAP: f32 = 10.;

fn call_pair_width(card: f32) -> f32 {
    2. * card + CARD_GAP
}

fn fits_call_header(width: f32, identity: f32, card: f32, pip: bool) -> bool {
    let actions = if pip { 82. } else { 38. };
    // Equal side columns keep the pair centered on the call pane.
    let side = CALL_PADDING + HEADER_GAP + identity.ceil().max(actions);
    width >= call_pair_width(card) + 2. * side
}

fn sort_chats(chats: &mut [&ChatSummary], now: i64) {
    use std::cmp::Reverse;
    chats.sort_by_key(|chat| {
        let muted = chat.muted_at(now);
        (
            muted,
            !muted && !chat.has_unread(),
            Reverse(chat.last_message_at),
        )
    });
}

macro_rules! chat_icon {
    ($name:literal, $side:expr, $color:expr) => {
        gpui::svg()
            .data(include_bytes!(concat!(
                "../../../assets/icons/",
                $name,
                ".svg"
            )))
            .size(px($side))
            .flex_shrink_0()
            .text_color($color)
    };
}

use crate::feed::ReadingPosition;

#[path = "appearance.rs"]
mod appearance;
#[path = "fold_ui.rs"]
mod fold_ui;

pub(crate) struct ChatBackdrop(pub gpui::WeakEntity<SeikaApp>);

impl gpui::Render for ChatBackdrop {
    fn render(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0
            .update(cx, |app, cx| {
                let mut pal = app.resolve_palette(app.last_system_dark);
                pal.metrics = app.metrics;
                pal.window_radius = crate::app::titlebar::window_radius(window);
                let mut layer = div().size_full().relative().overflow_hidden();
                // Composite a small blur kernel once per modal, keeping the result in GPUI's view cache.
                for (i, (x, y)) in [
                    (0., 0.),
                    (-3., -1.),
                    (3., 1.),
                    (-1., 3.),
                    (1., -3.),
                    (-1., -1.),
                    (1., 1.),
                    (1., -1.),
                    (-1., 1.),
                ]
                .into_iter()
                .enumerate()
                {
                    layer = layer.child(
                        div()
                            .id(("blur", i))
                            .absolute()
                            .left(px(x))
                            .top(px(y))
                            .bottom_0()
                            .right_0()
                            .flex()
                            .opacity(1. / (i + 1) as f32)
                            .child(app.render_sidebar(pal, cx))
                            .child(div().w(px(1.)).h_full().flex_shrink_0().bg(pal.border))
                            .child(app.render_main_pane(pal, window, cx)),
                    );
                }
                layer
            })
            .unwrap_or_else(|_| div())
    }
}

impl SeikaApp {
    pub(crate) fn chat_width(&self) -> f32 {
        (self.window_width - self.sidebar_width - 1.).max(0.)
    }

    fn feed_padding(&self) -> f32 {
        let w = self.chat_width();
        if w < 430. {
            11.
        } else if w < 600. {
            15.
        } else {
            (w * 0.04).clamp(19., 58.)
        }
    }

    fn settings_in_front(&self) -> bool {
        self.prefs.open
            && (self.prefs.adding_account()
                || self.prefs.focused
                || !self.main_window_active
                || self.prefs.popup.animating())
    }

    pub(crate) fn blur_chat(&self) -> bool {
        // Keep live video and incoming call controls current instead of freezing a call frame.
        (self.fold.dialog.is_some()
            || self.active_modal.is_some()
            || self.pending_confirm.is_some()
            || self.settings_in_front())
            && self.active_call.is_none()
            && self.incoming_call.is_none()
    }

    pub(crate) fn render_workspace(
        &self,
        pal: Palette,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let blur = self.blur_chat();
        let mut root = div()
            .relative()
            .size_full()
            .flex()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.prefs.focused = false;
                    this.chat.clear_selection();
                    let mut dirty = this.menus.devices.close();
                    if this.active_field != ActiveField::None {
                        this.active_field = ActiveField::None;
                        dirty = true;
                    }
                    dirty |= this.menus.call.close();
                    dirty |= this.menus.attachments.close();
                    dirty |= this.menus.emoji.close();
                    if dirty {
                        cx.notify();
                    }
                }),
            )
            .when(blur, |root| {
                root.child(
                    self.backdrop
                        .clone()
                        .cached(gpui::StyleRefinement::default().size_full()),
                )
            })
            .when(!blur, |root| {
                root.child(self.render_sidebar(pal, cx))
                    .child(div().w(px(1.)).h_full().flex_shrink_0().bg(pal.border))
                    .child(self.render_main_pane(pal, window, cx))
            })
            .child(
                div()
                    .id("sidebar-resize-handle")
                    .absolute()
                    .top_0()
                    .left(px(self.sidebar_width - 4.))
                    .w(px(9.))
                    .h_full()
                    .occlude()
                    .cursor_col_resize()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.start_sidebar_drag(ev.position.x);
                            this.dragging_field = None;
                            this.dragging_slider = None;
                            this.menus.create.close();
                            cx.notify();
                        }),
                    ),
            );

        if self.menus.create.visible().is_some() {
            let menu_left = (self.sidebar_width - 176.0).max(12.0);
            root = root.child(
                div()
                    .id("plus-menu-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.menus.create.close();
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .id("plus-dropdown-menu")
                            .occlude()
                            .absolute()
                            .top(px(54.0) - self.menus.create.shift())
                            .left(px(menu_left))
                            .map(|menu| self.menus.create.paint(menu))
                            .w(px(164.0))
                            .p(px(6.0))
                            .rounded(px(10.0))
                            .bg(pal.surface)
                            .border_1()
                            .border_color(pal.divider)
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .child(
                                div()
                                    .id("plus-menu-dm")
                                    .px(px(12.0))
                                    .py(px(8.0))
                                    .rounded(px(7.0))
                                    .hover(|s| s.bg(pal.item_hover))
                                    .text_size(px(pal.metrics.get(Metric::Menu)))
                                    .text_color(pal.text)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.menus.create.close();
                                        this.show_modal(ActiveModal::NewDm);
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(79).to_string()),
                            )
                            .child(
                                div()
                                    .id("plus-menu-group")
                                    .px(px(12.0))
                                    .py(px(8.0))
                                    .rounded(px(7.0))
                                    .hover(|s| s.bg(pal.item_hover))
                                    .text_size(px(pal.metrics.get(Metric::Menu)))
                                    .text_color(pal.text)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.menus.create.close();
                                        this.show_modal(ActiveModal::NewGroup);
                                        this.select_field_end(ActiveField::GroupName);
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(80).to_string()),
                            )
                            .child(
                                div()
                                    .id("plus-menu-bot")
                                    .px(px(12.0))
                                    .py(px(8.0))
                                    .rounded(px(7.0))
                                    .hover(|s| s.bg(pal.item_hover))
                                    .text_size(px(pal.metrics.get(Metric::Menu)))
                                    .text_color(pal.text)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_create_bot_modal();
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(81).to_string()),
                            ),
                    ),
            );
        }

        if self.menus.chat.visible().is_some() {
            root = root.child(self.render_chat_context_menu(pal, cx));
        }
        if let Some(dialog) = self.fold.dialog {
            let layer = match dialog {
                FoldDialog::Directory => self.render_directory(pal, cx),
                FoldDialog::DeleteChats => self.render_select_delete_confirm(pal, cx),
                FoldDialog::ShareGroup | FoldDialog::ShareBot => {
                    self.render_share_picker_overlay(pal, cx)
                }
            };
            root = root.child(layer.when(self.fold.dialog_motion.closing(), |layer| {
                layer.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                )
            }));
        }
        if self.menus.message.visible().is_some() {
            root = root.child(self.chat_popup(pal, cx));
        }
        if self.chat.gallery.is_some() {
            root = root.child(self.gallery_overlay(cx).rounded_b(px(pal.window_radius)));
        }
        if self.settings_in_front() && self.active_modal.is_none() {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_b(px(pal.window_radius))
                    .bg(pal.modal_backdrop.opacity(self.prefs.backdrop_opacity()))
                    .when(self.prefs.adding_account(), |layer| {
                        layer.occlude().on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.focus_preferences(cx);
                                cx.stop_propagation();
                            }),
                        )
                    }),
            );
        }
        if let Some(modal) = self.active_modal {
            root = root.child(self.render_modal_overlay(modal, pal, cx));
        } else if let Some(action @ ConfirmAction::OpenLocalFile(_)) = &self.pending_confirm {
            root = root.child(self.render_confirm_overlay(action, pal, cx));
        }

        root
    }

    pub(crate) fn chat_display_title(&self, chat: &ChatSummary) -> String {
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

    pub(crate) fn chat_avatar(
        &self,
        chat: &ChatSummary,
        title: &str,
        side: f32,
        presence_border: Option<gpui::Rgba>,
        pal: Palette,
    ) -> gpui::AnyElement {
        let me = self.session.as_ref().map(|session| session.user.id);
        let image = if chat.is_bot_dm {
            chat.bots
                .first()
                .and_then(|bot| self.bot_avatars.get(&bot.bot_id))
        } else if chat.kind == "direct" {
            chat.members
                .iter()
                .find(|m| Some(m.user_id) != me && m.avatar_url.is_some())
                .and_then(|peer| self.activity.avatars.get(&peer.user_id))
        } else {
            self.activity.group_avatars.get(&chat.id)
        };
        div()
            .relative()
            .flex_shrink_0()
            .size(px(side))
            .child(if let Some(avatar) = image {
                img(avatar.for_size(side))
                    .size(px(side))
                    .rounded_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            } else if chat.kind == "group" || chat.is_bot_dm {
                let color = if chat.is_bot_dm {
                    rgb(0x398bd3)
                } else {
                    rgb(0xed884a)
                };
                let symbol = if chat.is_bot_dm {
                    chat_icon!("bot", side * 0.54, rgb(0xffffff))
                } else {
                    chat_icon!("shapes", side * 0.54, rgb(0xffffff))
                };
                div()
                    .size_full()
                    .rounded_full()
                    .bg(color)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(symbol)
                    .into_any_element()
            } else {
                render_avatar_circle(title, side, false, false, pal).into_any_element()
            })
            .when_some(presence_border, |el, border| {
                el.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .right_0()
                        .size(px((side * 0.26).clamp(9., 15.)))
                        .rounded_full()
                        .bg(pal.success)
                        .border_2()
                        .border_color(border),
                )
            })
            .into_any_element()
    }

    fn render_sidebar(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let me_name = self
            .session
            .as_ref()
            .map(|s| s.user.display_name.clone())
            .unwrap_or_else(|| seika_core::APP_NAME.to_string());

        let compact = self.sidebar_width < 270.;
        let top_bar = div()
            .min_h(px(69.))
            .py(px(8.))
            .flex_shrink_0()
            .pl(px(if compact { 6. } else { 19. }))
            .pr(px(if compact { 6. } else { 13. }))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(2.))
            .child(
                div()
                    .id("sidebar-profile-btn")
                    .aria_label(me_name.clone())
                    .flex()
                    .items_center()
                    .gap(px(if compact { 5. } else { 11. }))
                    .min_w_0()
                    .pr(px(if compact { 6. } else { 10. }))
                    .cursor_pointer()
                    .rounded_full()
                    .hover(|s| s.bg(pal.item_hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_user_profile_modal();
                        cx.notify();
                    }))
                    .child(if let Some(avatar) = &self.my_avatar_image {
                        let side = pal.metrics.get(Metric::SelfAvatar);
                        img(avatar.for_size(side))
                            .w(px(side))
                            .h(px(side))
                            .flex_shrink_0()
                            .rounded_full()
                            .object_fit(ObjectFit::Cover)
                            .into_any_element()
                    } else {
                        render_avatar_circle(
                            &me_name,
                            pal.metrics.get(Metric::SelfAvatar),
                            false,
                            false,
                            pal,
                        )
                        .into_any_element()
                    })
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_size(px(pal.metrics.get(Metric::Me)))
                            .text_color(pal.text)
                            .min_w_0()
                            .truncate()
                            .child(me_name),
                    )
                    .child(profile_chevron(pal.muted)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .id("btn-top-plus")
                    .aria_label(self.i18n.t(13).to_owned())
                    .size(px(if compact { 38. } else { 44. }))
                    .rounded_full()
                    .hover(|s| s.bg(pal.item_hover))
                    .text_color(pal.tint)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_directory();
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }))
                    .child(chat_icon!(
                        "square-pen",
                        (pal.metrics.get(Metric::Plus) - 2.).max(10.),
                        pal.tint
                    )),
            );

        let top_bar = if self.fold.selected_chats.is_empty() {
            top_bar
        } else {
            self.render_selection_header(pal, cx)
        };

        let pad = if self.sidebar_width < 300. { 10. } else { 17. };
        let reveal = self.fold.search_h.value.clamp(0., 1.);
        let search_bar = (reveal > 0.005).then(|| {
            div()
                .id("sidebar-search-bar")
                .flex_shrink_0()
                .h(px((pal.metrics.get(Metric::TabsHeight) + 6.) * reveal))
                .overflow_hidden()
                .px(px(pad))
                .opacity(reveal)
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
                    this.handle_sidebar_wheel(ev, window, cx);
                }))
                .child(
                    self.render_pill_search(
                        "input-chat-search",
                        self.i18n.t(61),
                        &self.chat_search,
                        ActiveField::ChatSearch,
                        pal,
                        cx,
                    )
                    .child(
                        div()
                            .id("close-chat-search")
                            .aria_label(self.i18n.t(69).to_owned())
                            .size(px(32.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .hover(|b| b.bg(pal.surface))
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_chat_search();
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .child(render_cross_canvas(pal.muted)),
                    ),
                )
        });

        let categories = crate::app::motion::chat_categories(&self.chats);
        let active_cat_idx = categories
            .iter()
            .position(|&c| c == self.fold.category)
            .unwrap_or(0);
        let active_cat = categories[active_cat_idx];
        let cat_bar =
            if categories.len() > 1 {
                let labels: Vec<String> = categories
                    .iter()
                    .map(|&cat| match cat {
                        "Groups" => self.i18n.t(64).to_string(),
                        "People" => self.i18n.t(65).to_string(),
                        "Bots" => self.i18n.t(17).to_string(),
                        _ => self.i18n.t(340).to_string(),
                    })
                    .collect();
                Some(div().px(px(pad)).pb(px(4.)).flex_shrink_0().child(
                    self.render_segmented_pill(
                        "cat-pill",
                        &labels,
                        (active_cat_idx, self.fold.pill.value),
                        pal,
                        |this, i, cx| {
                            let cats = crate::app::motion::chat_categories(&this.chats);
                            this.fold.select_category(&cats, i);
                            this.ensure_anim_loop(cx);
                        },
                        cx,
                    ),
                ))
            } else {
                None
            };

        let query = self.chat_search.trim().to_lowercase();
        let matches_query = |c: &ChatSummary| -> bool {
            if query.is_empty() {
                return true;
            }
            self.chat_display_title(c).to_lowercase().contains(&query)
                || c.last_message_preview
                    .as_deref()
                    .is_some_and(|p| p.to_lowercase().contains(&query))
        };

        let mut list_inner = div()
            .w_full()
            .min_h_full()
            .flex()
            .flex_col()
            .pb(px(22.))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
                this.handle_sidebar_wheel(ev, window, cx);
                cx.stop_propagation();
            }));

        let now = Utc::now().timestamp();
        if active_cat != "All" {
            list_inner = list_inner.pt(px(12.));
            let mut filtered: Vec<&ChatSummary> = self
                .chats
                .iter()
                .filter(|c| crate::app::motion::chat_category(c) == active_cat && matches_query(c))
                .collect();
            sort_chats(&mut filtered, now);
            for chat in filtered {
                list_inner = list_inner.child(self.render_chat_row(chat, pal, cx));
            }
        } else {
            let mut groups: Vec<&ChatSummary> = self
                .chats
                .iter()
                .filter(|c| c.kind == "group" && matches_query(c))
                .collect();
            sort_chats(&mut groups, now);

            let mut people: Vec<&ChatSummary> = self
                .chats
                .iter()
                .filter(|c| c.kind == "direct" && !c.is_bot_dm && matches_query(c))
                .collect();
            sort_chats(&mut people, now);

            let mut bots: Vec<&ChatSummary> = self
                .chats
                .iter()
                .filter(|c| c.is_bot_dm && matches_query(c))
                .collect();
            sort_chats(&mut bots, now);

            if !groups.is_empty() {
                let total_unread: i64 = groups.iter().map(|c| c.unread_total()).sum();
                let badge = (total_unread > 0).then_some((total_unread, pal.tint));
                let collapsed = self.collapse_groups;
                list_inner = list_inner.child(render_section_header(
                    "sec-groups",
                    self.i18n.t(64),
                    collapsed,
                    badge,
                    pal,
                    cx.listener(|this, _, _, cx| {
                        this.collapse_groups = !this.collapse_groups;
                        cx.notify();
                    }),
                ));
                if !collapsed {
                    for chat in &groups {
                        list_inner = list_inner.child(self.render_chat_row(chat, pal, cx));
                    }
                }
            }

            if !people.is_empty() {
                let total_unread: i64 = people.iter().map(|c| c.unread_total()).sum();
                let badge = (total_unread > 0).then_some((total_unread, pal.tint));
                let collapsed = self.collapse_people;
                list_inner = list_inner.child(render_section_header(
                    "sec-people",
                    self.i18n.t(65),
                    collapsed,
                    badge,
                    pal,
                    cx.listener(|this, _, _, cx| {
                        this.collapse_people = !this.collapse_people;
                        cx.notify();
                    }),
                ));
                if !collapsed {
                    for chat in &people {
                        list_inner = list_inner.child(self.render_chat_row(chat, pal, cx));
                    }
                }
            }

            if !bots.is_empty() {
                let total_unread: i64 = bots.iter().map(|c| c.unread_total()).sum();
                let badge = (total_unread > 0).then_some((total_unread, pal.tint));
                let collapsed = self.collapse_bots;
                list_inner = list_inner.child(render_section_header(
                    "sec-bots",
                    self.i18n.t(17),
                    collapsed,
                    badge,
                    pal,
                    cx.listener(|this, _, _, cx| {
                        this.collapse_bots = !this.collapse_bots;
                        cx.notify();
                    }),
                ));
                if !collapsed {
                    for chat in &bots {
                        list_inner = list_inner.child(self.render_chat_row(chat, pal, cx));
                    }
                }
            }
        }

        let bounce_y = self.fold.sidebar_bounce.offset();
        let page_x = self.fold.page_x.value;
        let list = div()
            .flex_1()
            .mb(px(pal.window_radius))
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("sidebar-chat-list")
                    .track_scroll(&self.fold.sidebar_scroll)
                    .relative()
                    .when(bounce_y.abs() > 0.1, |el| el.top(px(bounce_y)))
                    .when(page_x.abs() > 0.1, |el| el.left(px(page_x)))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .overflow_x_hidden()
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
                        this.handle_sidebar_wheel(ev, window, cx);
                    }))
                    .child(list_inner),
            );

        let mut sidebar = div()
            .relative()
            .w(px(self.sidebar_width))
            .flex_shrink_0()
            .h_full()
            .bg(pal.sidebar)
            .rounded_bl(px(pal.window_radius))
            .flex()
            .flex_col()
            .child(top_bar)
            .children(search_bar);

        if let Some(bar) = cat_bar {
            sidebar = sidebar.child(bar);
        }
        if self.idle.values().any(|a| a.unread > 0 || a.ring.is_some()) {
            sidebar = sidebar.child(self.account_list(pal, cx, false));
        }
        sidebar = sidebar.child(list);

        sidebar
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
        let last = self.messages.last().filter(|msg| {
            selected && msg.chat_id == chat_id && Some(msg.created_at) == chat.last_message_at
        });
        let voice = last.is_some_and(|msg| {
            msg.body.trim().is_empty()
                && msg
                    .attachments
                    .iter()
                    .any(|a| crate::app::voice::is_voice(&a.filename))
        });
        let preview = if voice {
            self.i18n.t(430).to_owned()
        } else if let Some(history) = &chat.last_call_history {
            if history.active {
                self.i18n.t(283).to_owned()
            } else if !history.answered {
                self.i18n
                    .t(
                        if history.initiator == self.session.as_ref().map(|s| s.user.id) {
                            285
                        } else {
                            246
                        },
                    )
                    .to_owned()
            } else {
                let group = chat.kind == "group";
                let duration = if group {
                    history.total_seconds
                } else {
                    history.talk_seconds
                };
                let time = if duration >= 3600 {
                    format!(
                        "{:02}:{:02}:{:02}",
                        duration / 3600,
                        duration / 60 % 60,
                        duration % 60
                    )
                } else {
                    format!("{:02}:{:02}", duration / 60, duration % 60)
                };
                format!("{} · {time}", self.i18n.t(if group { 249 } else { 244 }))
            }
        } else {
            let raw = chat
                .last_message_preview
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(if chat.kind == "group" {
                    if chat.governance_mode == "communist" {
                        self.i18n.t(16)
                    } else {
                        self.i18n.t(80)
                    }
                } else {
                    ""
                });
            crate::rich::plain_preview(raw, self.i18n.t(151), self.i18n.t(375))
                .trim_start_matches([' ', '\t'])
                .to_owned()
        };
        let unread = chat.unread_count;
        let has_missed_call = self.missed_calls.contains(&chat_id);
        let has_call = chat.active_call_id.is_some();

        let missed = chat.last_call_history.as_ref().is_some_and(|history| {
            !history.active
                && !history.answered
                && history.initiator != self.session.as_ref().map(|s| s.user.id)
        });
        let sub_color = if missed {
            pal.danger
        } else if selected || has_call {
            pal.tint
        } else {
            pal.muted
        };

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
                            .text_size(px(pal.metrics.get(Metric::ChatName)))
                            .text_color(pal.text)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .line_height(px(pal.metrics.get(Metric::ChatName) * 1.35))
                            .truncate()
                            .child(title.clone()),
                    )
                    .when(chat.muted(), |el| {
                        el.child(chat_icon!("bell-off", 14., pal.muted))
                    }),
            );

        let preview_lines = usize::from(self.config.preview_lines.clamp(1, 4));
        let mut preview_box = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .text_size(px(pal.metrics.get(Metric::Preview)))
            .line_height(px(pal.metrics.get(Metric::Preview) * 1.45))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(sub_color);
        if preview.is_empty() {
            preview_box = preview_box.child(div().truncate().child(SharedString::from(" ")));
        } else {
            for line in preview.split('\n').take(preview_lines) {
                preview_box = preview_box.child(div().truncate().child(if line.is_empty() {
                    SharedString::from(" ")
                } else {
                    SharedString::from(line.to_owned())
                }));
            }
        }
        let mut bottom_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .min_w_0()
            .when(missed, |row| {
                row.child(chat_icon!("phone-missed", 15., sub_color))
            })
            .when(voice, |row| row.child(chat_icon!("mic", 15., sub_color)))
            .child(preview_box);

        if let Some(stamp) = chat.last_message_at.filter(|_| self.sidebar_width >= 284.) {
            let time = stamp.with_timezone(&Local);
            let age = (Local::now().date_naive() - time.date_naive()).num_days();
            let text = match age {
                0 => time.format("%H:%M").to_string(),
                1 => self.i18n.t(413).to_owned(),
                2..=7 => self
                    .i18n
                    .t(431 + time.weekday().num_days_from_monday())
                    .to_owned(),
                _ => time.format("%d.%m").to_string(),
            };
            let me = self.session.as_ref().map(|s| s.user.id);
            let outgoing = !chat.is_bot_dm
                && chat.last_call_history.is_none()
                && last.map_or(chat.last_message_is_mine, |m| {
                    m.sender_user_id.is_some() && m.sender_user_id == me
                });
            top_row = top_row.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when(outgoing, |row| {
                        if me.is_some_and(|id| {
                            crate::app::activity::all_read(&chat.members, id, stamp)
                        }) {
                            row.child(chat_icon!("check-check", 16., pal.tint))
                        } else {
                            row.child(chat_icon!("check", 16., pal.muted))
                        }
                    })
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_size(px(pal.metrics.get(Metric::ChatTime)))
                    .text_color(if selected { pal.tint } else { pal.muted })
                    .child(text),
            );
        }
        let has_trailing = has_missed_call || has_call || unread > 0 || chat.manual_unread;
        let mut badges = div().flex().items_center().gap(px(5.));
        if has_missed_call {
            badges = badges.child(div().w(px(8.0)).h(px(8.0)).rounded(px(4.0)).bg(pal.danger));
        }
        if has_call {
            badges = badges.child(render_handset(pal.success, 17.0));
        }
        if unread > 0 {
            let badge_color = pal.accent;
            let badge_text = pal.accent_text;
            badges = badges.child(
                div()
                    .min_w(px(20.))
                    .min_h(px(20.))
                    .flex_shrink_0()
                    .line_height(px(pal.metrics.get(Metric::Badge) + 4.))
                    .px(px(5.))
                    .rounded_full()
                    .bg(badge_color)
                    .text_color(badge_text)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(pal.metrics.get(Metric::Badge)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(format!("{unread}")),
            );
        } else if chat.manual_unread {
            badges = badges.child(
                div()
                    .size(px(9.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(pal.accent),
            );
        }

        if has_trailing {
            bottom_row = bottom_row.child(badges.flex_shrink_0());
        }
        let checked = self.fold.selected_chats.contains(&chat_id);
        let highlighted = selected || checked;
        let row_bg = if highlighted { pal.soft } else { pal.sidebar };
        div()
            .id(SharedString::from(format!("chat-row-{chat_id}")))
            .min_h(px(pal.metrics.get(Metric::ChatRowHeight)))
            .flex_shrink_0()
            .border_l(px(3.))
            .border_color(if highlighted {
                pal.selection_fill(pal.sidebar).0
            } else {
                gpui::rgba(0)
            })
            .px(px(if self.sidebar_width < 280. { 10. } else { 20. }))
            .py(px(6.))
            .bg(row_bg)
            .hover(move |s| if highlighted { s } else { s.bg(pal.item_hover) })
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(12.0))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.menus.mute.clear();
                    this.menus.chat.show((ev.position, chat_id));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if !this.fold.selected_chats.is_empty() {
                    this.toggle_selected_chat(chat_id);
                } else {
                    this.select_chat(chat_id);
                    window.focus(&this.focus_handle, cx);
                }
                cx.notify();
            }))
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .child(self.chat_avatar(
                        chat,
                        &title,
                        pal.metrics.get(Metric::ChatAvatar),
                        (online && !checked).then_some(row_bg),
                        pal,
                    ))
                    .when(checked, |el| {
                        el.child(
                            div()
                                .absolute()
                                .right(px(-2.0))
                                .bottom(px(-2.0))
                                .size(px(18.0))
                                .rounded_full()
                                .bg(pal.accent)
                                .text_color(pal.accent_text)
                                .text_size(px(11.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child("✓"),
                        )
                    }),
            )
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

    fn render_main_pane(
        &self,
        pal: Palette,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut container = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .bg(pal.chat_bg)
            .rounded_br(px(pal.window_radius))
            .drag_over::<gpui::ExternalPaths>(move |style, _, _, _| {
                style
                    .border_2()
                    .border_color(pal.accent)
                    .bg(pal.surface_alt)
            })
            .on_drop(cx.listener(|app, files: &gpui::ExternalPaths, _, cx| {
                app.add_files(files.paths());
                cx.notify();
            }))
            .flex()
            .flex_col();

        // Incoming call banner
        if let Some(alert) = &self.incoming_call {
            let ring_chat_id = alert.chat_id;
            let ring_call_id = alert.call_id;
            container = container.child(
                div()
                    .px(px(16.0))
                    .py(px(10.0))
                    .bg(pal.success)
                    .text_color(on_fill(pal.success))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::Ring)))
                            .child(format!("{}: {}", self.i18n.t(73), alert.caller_name)),
                    )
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
                                    .text_size(px(pal.metrics.get(Metric::Ring)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this
                                            .incoming_call
                                            .as_ref()
                                            .is_some_and(|r| r.call_id == ring_call_id)
                                        {
                                            this.select_chat(ring_chat_id);
                                            if this.selected_chat_id == Some(ring_chat_id) {
                                                this.join_call(Some(ring_call_id));
                                            }
                                        }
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
                                    .text_color(on_fill(pal.danger))
                                    .text_size(px(pal.metrics.get(Metric::Ring)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dismiss_incoming_call();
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
            let button = |id: &'static str, label, fill| {
                div()
                    .id(id)
                    .min_w_0()
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .bg(fill)
                    .text_color(on_fill(fill))
                    .text_size(px(pal.metrics.get(Metric::SmallButton)))
                    .text_center()
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.9))
                    .child(self.i18n.t(label).to_owned())
            };
            let actions = div()
                .flex()
                .min_w_0()
                .gap(px(8.))
                .child(
                    button("btn-return-call", 481, pal.surface).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.select_chat(call_chat_id);
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button("btn-bar-hangup", 21, pal.danger).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.leave_active_call();
                            cx.notify();
                        },
                    )),
                );
            container = container.child(
                div()
                    .flex_shrink_0()
                    .px(px(16.))
                    .py(px(8.))
                    .bg(pal.accent)
                    .text_color(pal.accent_text)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::Bar)))
                            .child(self.i18n.t(480).to_owned()),
                    )
                    .child(actions),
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
                    .text_size(px(pal.metrics.get(Metric::Error)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(err.clone())
                    .child(render_close_cross_btn(
                        "btn-close-err",
                        pal,
                        cx.listener(|this, _, _, cx| {
                            this.error_banner = None;
                            cx.notify();
                        }),
                    )),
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
                        .text_size(px(pal.metrics.get(Metric::Empty)))
                        .child(self.i18n.t(66).to_string()),
                ),
            );
        };

        let in_this_call = self
            .active_call
            .as_ref()
            .map(|c| c.chat_id == chat.id)
            .unwrap_or(false);

        let chat_x = self.fold.chat_x.value;
        let mut pane = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .when(chat_x.abs() > 0.1, |el| el.left(px(chat_x)));

        if self.phone.pending == Some(chat.id) {
            pane = pane.child(
                div()
                    .h(px(self.call_stage_height))
                    .bg(pal.chat_bg)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(18.))
                    .text_color(pal.text)
                    .child(self.chat_avatar(
                        chat,
                        &self.chat_display_title(chat),
                        pal.metrics.get(Metric::CallAvatar),
                        None,
                        pal,
                    ))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::Title)))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(self.chat_display_title(chat)),
                    )
                    .child(self.i18n.t(250).to_owned())
                    .child(
                        div()
                            .id("cancel-connect")
                            .w(px(76.))
                            .h(px(48.))
                            .rounded_full()
                            .bg(rgb(0xe33340))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.leave_active_call();
                                cx.notify();
                            }))
                            .child(render_hangup(1.)),
                    ),
            );
        } else if !in_this_call {
            if let Some((failed_chat, failed_call)) = self.phone.failed
                && failed_chat == chat.id
            {
                pane = pane.child(
                    div()
                        .id("retry-call")
                        .px(px(20.))
                        .py(px(8.))
                        .text_color(pal.tint)
                        .cursor_pointer()
                        .child(self.i18n.t(252).to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.join_call(Some(failed_call));
                            cx.notify();
                        })),
                );
            }
            pane = pane.child(self.render_chat_header(chat, pal, cx));
        }

        // Call stage when in call in this chat
        if in_this_call {
            pane = pane.child(self.render_call_stage(chat, pal, window, cx));
            if !self.call_fullscreen {
                pane = pane.child(
                    div()
                        .id("call-stage-resize-handle")
                        .w_full()
                        .h(px(5.0))
                        .flex_shrink_0()
                        .cursor_ns_resize()
                        .bg(pal.border)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                this.start_call_stage_resize(ev.position.y);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                );
            }
        }

        // Messages feed + composer (hidden only when call stage is expanded fullscreen)
        if !(in_this_call && self.call_fullscreen) {
            pane = pane
                .child(self.render_messages_feed(chat, pal, cx))
                .child(self.chat_tail(chat, pal, cx));
        }

        container.child(pane)
    }

    fn render_chat_header(
        &self,
        chat: &ChatSummary,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let title = self.chat_display_title(chat);
        let online = self.chat_is_peer_online(chat);
        let bot_dm_bot = if chat.is_bot_dm {
            chat.bots.first()
        } else {
            None
        };
        let subtitle = if let Some(status) = self.typing_status(chat) {
            status
        } else if chat.kind == "group" {
            let mode = if chat.governance_mode == "communist" {
                self.i18n.t(16)
            } else {
                self.i18n.t(15)
            };
            format!("{} {} · {mode}", chat.members.len(), self.i18n.t(76))
        } else if chat.is_bot_dm {
            "BOT".to_string()
        } else if online {
            self.i18n.t(336).to_owned()
        } else {
            let mine = self.session.as_ref().map(|s| s.user.id);
            chat.members
                .iter()
                .find(|m| Some(m.user_id) != mine)
                .and_then(|peer| {
                    let stamp =
                        relative_stamp(&self.i18n, peer.last_seen_at?, Local::now().date_naive());
                    let label = match peer.last_seen_form.as_deref() {
                        Some("feminine") => 334,
                        Some("plural") => 335,
                        _ => 333,
                    };
                    Some(self.i18n.t_fmt(label, &[("when", &stamp)]))
                })
                .unwrap_or_else(|| self.i18n.t(337).to_owned())
        };

        let compact = self.chat_width() < 500.;
        let action_size = if compact { 38. } else { 44. };
        let reveal = self.fold.msg_search_reveal.value.clamp(0., 1.);
        let (search_width, fits_title) = chat_search_layout(self.chat_width(), chat.is_bot_dm);
        let show_title = fits_title || reveal <= 0.005;
        let mut header_actions = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(if compact { 2. } else { 9. }))
            .when(reveal > 0.005, |actions| {
                actions.child(
                    div()
                        .w(px(search_width * reveal))
                        .overflow_hidden()
                        .opacity(reveal)
                        .child(self.render_pill_search(
                            "input-msg-search",
                            self.i18n.t(364),
                            &self.fold.message_search,
                            ActiveField::MessageSearch,
                            pal,
                            cx,
                        )),
                )
            })
            .child(
                div()
                    .id("btn-chat-search")
                    .aria_label(self.i18n.t(364).to_owned())
                    .size(px(action_size))
                    .rounded_full()
                    .bg(if self.fold.message_search_open {
                        pal.accent
                    } else {
                        gpui::rgba(0)
                    })
                    .hover(|s| {
                        s.bg(if self.fold.message_search_open {
                            pal.accent
                        } else {
                            pal.item_hover
                        })
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_message_search();
                        if this.fold.message_search_open {
                            window.focus(&this.focus_handle, cx);
                        }
                        cx.notify();
                    }))
                    .child(chat_icon!(
                        "search",
                        22.,
                        if self.fold.message_search_open {
                            pal.accent_text
                        } else {
                            pal.muted
                        }
                    )),
            );
        if !chat.is_bot_dm {
            let expected = chat.active_call_id;
            header_actions = header_actions.child(
                div()
                    .id("btn-header-call")
                    .aria_label(
                        self.i18n
                            .t(if chat.active_call_id.is_some() {
                                20
                            } else {
                                19
                            })
                            .to_string(),
                    )
                    .size(px(action_size))
                    .rounded_full()
                    .bg(pal.success)
                    .shadow(vec![gpui::BoxShadow {
                        color: pal.success.opacity(0.20).into(),
                        inset: false,
                        offset: point(px(0.), px(4.)),
                        blur_radius: px(9.),
                        spread_radius: px(0.),
                    }])
                    .hover(|s| s.bg(pal.success.blend(on_fill(pal.success).opacity(0.08))))
                    .text_color(rgb(0xffffff))
                    .text_size(px(pal.metrics.get(Metric::HeaderAction)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.join_call(expected);
                        cx.notify();
                    }))
                    .when(self.is_connecting_call(), |b| b.child("…"))
                    .when(!self.is_connecting_call(), |b| {
                        b.child(chat_icon!("phone", 21., rgb(0xffffff)))
                    }),
            );
        }
        let header_avatar = self.chat_avatar(
            chat,
            &title,
            pal.metrics.get(Metric::HeaderAvatar),
            online.then_some(pal.surface),
            pal,
        );

        let header_identity = {
            let mut id_box = div()
                .id("chat-header-identity")
                .flex()
                .items_center()
                .gap(px(if compact { 8. } else { 13. }))
                .min_w_0()
                .py(px(4.0))
                .rounded(px(14.0))
                .child(header_avatar)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .line_height(px(pal.metrics.get(Metric::Title) * 1.36))
                                .text_size(px(pal.metrics.get(Metric::Title) + 0.5))
                                .text_color(pal.text)
                                .truncate()
                                .child(title),
                        )
                        .when(!subtitle.is_empty(), |el| {
                            el.child(
                                div()
                                    .truncate()
                                    .text_size(px(pal.metrics.get(Metric::Status)))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if online { pal.online } else { pal.muted })
                                    .child(subtitle),
                            )
                        }),
                );

            if let Some(bot) = bot_dm_bot {
                let bot_id = bot.bot_id;
                id_box = id_box
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.item_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_bot_profile(bot_id);
                        cx.notify();
                    }));
            } else if !chat.is_bot_dm {
                let profile = if chat.kind == "group" {
                    ActiveModal::GroupInfo
                } else {
                    ActiveModal::PeerProfile
                };
                id_box = id_box
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.item_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.show_modal(profile);
                        cx.notify();
                    }));
            }
            id_box
        };

        // Extend the moving header's background under the clipped edge of the sidebar.
        let overlap = self.fold.chat_x.value.max(0.);
        div()
            .min_h(px(69.))
            .py(px(5.))
            .flex_shrink_0()
            .ml(px(-overlap))
            .pl(px(overlap + if compact { 10. } else { 23. }))
            .pr(px(if compact { 10. } else { 20. }))
            .bg(pal.surface)
            .border_b_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .gap(px(if compact { 3. } else { 9. }))
            .when(show_title, |header| {
                header.justify_between().child(header_identity)
            })
            .when(!show_title, |header| header.justify_end())
            .child(header_actions)
    }

    fn screen_preset_short_label(&self, preset: ScreenQualityPreset) -> String {
        match preset {
            ScreenQualityPreset::Low => "720p".to_string(),
            ScreenQualityPreset::Medium => "1080p".to_string(),
            ScreenQualityPreset::High => "1440p".to_string(),
            ScreenQualityPreset::Original => self.i18n.t(86).to_string(),
        }
    }

    fn ring_button(
        &self,
        user: uuid::Uuid,
        small: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let busy = self.phone.rings.contains_key(&user);
        div()
            .id(SharedString::from(format!("ring-{user}")))
            .aria_label(self.i18n.t(253).to_string())
            .relative()
            .size(px(if small { 24. } else { 40. }))
            .rounded_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(if busy { rgb(0x445149) } else { rgb(0x20ae5a) })
            .when(!busy, |d| d.cursor_pointer().hover(|s| s.bg(rgb(0x179949))))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.ring_again(user);
                cx.notify();
            }))
            .child(render_handset(rgb(0xffffff), if small { 15. } else { 20. }))
            .when(!small, |b| {
                b.child(
                    canvas(
                        |_, _, _| {},
                        |b, _, window, _| {
                            let p = |x, y| b.origin + point(px(x), px(y));
                            let mut path = PathBuilder::stroke(px(1.7));
                            path.move_to(p(33., 21.));
                            for k in 1..=42 {
                                let angle = k as f32 * 0.13;
                                path.line_to(p(20. + 13. * angle.cos(), 20. + 13. * angle.sin()));
                            }
                            path.move_to(p(23., 11.));
                            path.line_to(p(29., 11.));
                            path.line_to(p(29., 5.));
                            if let Ok(path) = path.build() {
                                window.paint_path(path, rgb(0xffffff));
                            }
                        },
                    )
                    .absolute()
                    .inset_0()
                    .size_full(),
                )
            })
    }

    fn render_call_stage(
        &self,
        chat: &ChatSummary,
        pal: Palette,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut tiles: Vec<&RenderedVideoTile> = self.video_tiles.values().collect();
        tiles.sort_by(|a, b| b.is_screen.cmp(&a.is_screen).then(a.id.cmp(&b.id)));
        let has_screen_tile = tiles.iter().any(|t| t.is_screen);
        let pip_active = self.pip_open.load(Ordering::Relaxed);
        if pip_active {
            tiles.retain(|t| !t.is_screen);
        }
        let absent = self.absent_members(chat);
        let group = chat.kind == "group";
        let show_list = group && !absent.is_empty() && self.phone.absent;
        if show_list {
            tiles.clear();
        }
        let cards = tiles.is_empty();
        let stop = self.stop_target().is_some();

        let status_label =
            if self.call_snapshot.connected && self.call_snapshot.participants.is_empty() {
                self.i18n.t(251).to_string()
            } else if self.call_snapshot.connected {
                self.i18n.t(124).to_string()
            } else {
                self.call_snapshot.status_text.clone()
            };

        let title = self.chat_display_title(chat);
        let card_width = pal
            .metrics
            .get(Metric::CardWidth)
            .max(pal.metrics.get(Metric::CallAvatar) + 24.);
        let inline = chat.kind == "direct"
            && cards
            && self.pending_screen_rx.is_none()
            && self.call_snapshot.participants.len() == 1
            && self.call_snapshot.hidden_screen_senders.is_empty()
            && {
                let measure = |s: &str, metric, weight| {
                    let mut run = window.text_style().to_run(s.len());
                    run.font.weight = weight;
                    f32::from(
                        window
                            .text_system()
                            .layout_line(s, px(pal.metrics.get(metric)), &[run], None)
                            .width,
                    )
                };
                let name = measure(&title, Metric::Title, gpui::FontWeight::BOLD);
                let status =
                    measure(&status_label, Metric::CallStatus, gpui::FontWeight::NORMAL) + 14.;
                let identity = pal.metrics.get(Metric::HeaderAvatar) + 10. + name.max(status);
                fits_call_header(self.chat_width(), identity, card_width, has_screen_tile)
            };
        let mut top_left = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(10.))
            .child(self.chat_avatar(
                chat,
                &title,
                pal.metrics.get(Metric::HeaderAvatar),
                None,
                pal,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_size(px(pal.metrics.get(Metric::Title)))
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().size(px(8.)).rounded_full().flex_shrink_0().bg(
                                if self.call_snapshot.connected {
                                    pal.success
                                } else {
                                    pal.muted
                                },
                            ))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(pal.metrics.get(Metric::CallStatus)))
                                    .text_color(pal.muted)
                                    .child(status_label),
                            ),
                    ),
            );

        for sender_id in &self.call_snapshot.hidden_screen_senders {
            let sid = sender_id.clone();
            let sender_name = self
                .call_snapshot
                .participants
                .iter()
                .find(|p| p.identity == sid)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| sid.clone());
            top_left = top_left.child(
                div()
                    .id(SharedString::from(format!("btn-resume-screen-{sid}")))
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .bg(pal.accent)
                    .text_color(pal.accent_text)
                    .text_size(px(pal.metrics.get(Metric::SmallButton)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.resume_remote_screen(sid.clone());
                        cx.notify();
                    }))
                    .child(format!("{}: {}", self.i18n.t(121), sender_name)),
            );
        }

        let mut top_right = div().flex().flex_shrink_0().items_center().gap(px(6.0));
        if has_screen_tile {
            top_right = top_right.child(
                div()
                    .id("btn-call-pip")
                    .w(px(38.))
                    .h(px(38.))
                    .rounded_full()
                    .bg(if pip_active {
                        pal.accent
                    } else {
                        pal.surface_alt
                    })
                    .hover(|s| {
                        s.bg(if pip_active {
                            pal.accent
                        } else {
                            pal.item_hover
                        })
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_pip_window(cx);
                        cx.notify();
                    }))
                    .child(render_pip_icon(if pip_active {
                        pal.accent_text
                    } else {
                        pal.text
                    })),
            );
        }
        if group && !absent.is_empty() {
            top_right = top_right.child(
                div()
                    .id("missing")
                    .aria_label(self.i18n.t(if show_list { 281 } else { 254 }).to_string())
                    .cursor_pointer()
                    .size(px(38.))
                    .rounded_full()
                    .bg(if show_list {
                        pal.accent
                    } else {
                        pal.surface_alt
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.phone.absent = !this.phone.absent;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .items_center()
                            .child(div().size(px(8.)).rounded_full().bg(if show_list {
                                pal.accent_text
                            } else {
                                pal.text
                            }))
                            .child(
                                div()
                                    .w(px(16.))
                                    .h(px(7.))
                                    .rounded_t(px(7.))
                                    .bg(if show_list { pal.accent_text } else { pal.text }),
                            ),
                    ),
            );
        }
        top_right = top_right.child(
            div()
                .id("btn-call-fullscreen")
                .w(px(38.))
                .h(px(38.))
                .rounded_full()
                .bg(if self.call_fullscreen {
                    pal.accent
                } else {
                    pal.surface_alt
                })
                .hover(|s| {
                    s.bg(if self.call_fullscreen {
                        pal.accent
                    } else {
                        pal.item_hover
                    })
                })
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_call_expanded(!this.call_fullscreen);
                    cx.notify();
                }))
                .child(render_expand_icon(
                    self.call_fullscreen,
                    if self.call_fullscreen {
                        pal.accent_text
                    } else {
                        pal.text
                    },
                )),
        );

        let stage_top = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(HEADER_GAP))
            .flex_shrink_0()
            .child(top_left.when(inline, |d| d.flex_1()));

        let mut video_area = div()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .when(tiles.is_empty(), |el| el.flex_wrap())
            .items_center()
            .justify_center()
            .gap(px(CARD_GAP));

        if tiles.is_empty() {
            if show_list {
            } else if self.pending_screen_rx.is_some() {
                video_area = video_area.child(
                    div()
                        .text_size(px(pal.metrics.get(Metric::CallStatus)))
                        .text_color(pal.muted)
                        .child(self.i18n.t(118).to_string()),
                );
            } else {
                let me = self
                    .session
                    .as_ref()
                    .map_or("You", |s| s.user.display_name.as_str());
                let avatar = pal.metrics.get(Metric::CallAvatar);
                let participant = pal.metrics.get(Metric::Participant);
                let card = |name: &str,
                            image: Option<&AvatarImage>,
                            speaking: bool,
                            mic: bool,
                            output: bool| {
                    let face = match image {
                        Some(pic) => img(pic.for_size(avatar))
                            .size(px(avatar))
                            .flex_shrink_0()
                            .rounded_full()
                            .object_fit(ObjectFit::Cover)
                            .into_any_element(),
                        None => {
                            render_avatar_circle(name, avatar, false, false, pal).into_any_element()
                        }
                    };
                    div()
                        .w(px(card_width))
                        .min_h(px(pal.metrics.get(Metric::CardHeight)))
                        .flex_shrink_0()
                        .py(px(10.))
                        .px(px(8.))
                        .rounded(px(19.))
                        .bg(pal.surface_alt)
                        .border_2()
                        .border_color(if speaking && !mic {
                            pal.success
                        } else {
                            pal.border
                        })
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .child(face)
                        .child(
                            div()
                                .max_w_full()
                                .text_size(px(participant))
                                .text_color(pal.text)
                                .truncate()
                                .child(name.to_owned()),
                        )
                        .when(mic || output, |d| d.child(audio_indicators(mic, output)))
                };
                video_area = video_area.child(card(
                    me,
                    self.my_avatar_image.as_ref(),
                    self.call_snapshot.local_speaking,
                    !self.call_snapshot.mic_enabled,
                    self.audio.call_volume_percent == 0,
                ));
                for p in &self.call_snapshot.participants {
                    let face = p
                        .identity
                        .parse()
                        .ok()
                        .and_then(|id: uuid::Uuid| self.activity.avatars.get(&id));
                    video_area = video_area.child(card(
                        &p.name,
                        face,
                        p.is_speaking,
                        p.mic_muted,
                        p.output_muted,
                    ));
                }
            }
        } else {
            for tile in tiles {
                let (speaking, mic, output) = if tile.id.starts_with("local:") {
                    (
                        self.call_snapshot.local_speaking,
                        !self.call_snapshot.mic_enabled,
                        self.audio.call_volume_percent == 0,
                    )
                } else {
                    self.call_snapshot
                        .participants
                        .iter()
                        .find(|p| Some(p.identity.as_str()) == tile.id.split(':').next())
                        .map_or((false, false, false), |p| {
                            (p.is_speaking, p.mic_muted, p.output_muted)
                        })
                };
                let tile_speaking = speaking && !mic;

                let mut card = div()
                    .rounded(px(18.))
                    .bg(rgb(0x000000))
                    .border_2()
                    .border_color(if tile_speaking {
                        pal.success
                    } else {
                        pal.border
                    })
                    .overflow_hidden()
                    .flex()
                    .flex_col();

                card = card.flex_1().min_w_0().h_full().min_h_0();

                let mut footer = div()
                    .px(px(10.0))
                    .py(px(4.0))
                    .flex_shrink_0()
                    .absolute()
                    .bottom(px(4.))
                    .left_0()
                    .right_0()
                    .when(!tile.is_screen, |d| d.bg(gpui::rgba(0x101014b0)).bottom_0())
                    .flex()
                    .items_center()
                    .when(tile.is_screen, |d| d.justify_between())
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::Video)))
                            .text_color(rgb(0xffffff))
                            .when(tile.is_screen, |d| {
                                d.min_w_0()
                                    .rounded(px(9.))
                                    .px(px(9.))
                                    .py(px(4.))
                                    .bg(gpui::rgba(0x101014b8))
                            })
                            .truncate()
                            .child(if tile.id == "local:screen" {
                                self.session
                                    .as_ref()
                                    .map(|s| s.user.display_name.clone())
                                    .unwrap_or_default()
                            } else {
                                tile.label.clone()
                            }),
                    );

                if !tile.is_screen && (mic || output) {
                    footer = footer.child(audio_indicators(mic, output));
                }

                if tile.is_screen && !tile.id.starts_with("local:") && !stop {
                    let sender_id = tile
                        .id
                        .strip_suffix(":screen")
                        .unwrap_or(&tile.id)
                        .to_string();
                    footer = footer.child(div().flex_1());
                    if let Ok(id) = sender_id.parse() {
                        footer = footer.child(self.stream_button(id, 34., false, pal, cx));
                    }
                    let btn_id = SharedString::from(format!("btn-stop-remote-screen-{sender_id}"));
                    footer = footer.child(
                        div()
                            .id(btn_id)
                            .flex_shrink_0()
                            .size(px(34.))
                            .bg(pal.surface_alt)
                            .rounded_full()
                            .hover(|s| s.bg(pal.item_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stop_or_hide_remote_screen(sender_id.clone());
                                cx.notify();
                            }))
                            .child(render_cross_canvas(pal.danger)),
                    );
                }

                video_area = video_area.child(
                    card.relative()
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .overflow_hidden()
                                .child(
                                    img(tile.image.clone())
                                        .absolute()
                                        .inset_0()
                                        .size_full()
                                        .object_fit(ObjectFit::Contain),
                                ),
                        )
                        .child(footer),
                );
            }
        }

        let mut missing = div()
            .flex()
            .gap(px(10.))
            .items_center()
            .justify_center()
            .flex_wrap();
        if group && (show_list || self.phone.first_minutes) {
            for m in &absent {
                let card = div()
                    .w(px(pal
                        .metrics
                        .get(Metric::CardWidth)
                        .max(pal.metrics.get(Metric::CallAvatar) + 24.)))
                    .min_h(px(pal.metrics.get(Metric::CardHeight)))
                    .py(px(12.))
                    .flex_shrink_0()
                    .rounded(px(12.))
                    .bg(pal.surface)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(div().opacity(0.48).child(self.member_face(
                        m,
                        pal.metrics.get(Metric::CallAvatar),
                        pal,
                    )))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .max_w_full()
                            .px(px(6.))
                            .child(self.ring_button(m.user_id, true, cx))
                            .child(
                                div()
                                    .text_size(px(pal.metrics.get(Metric::Participant)))
                                    .text_color(pal.muted)
                                    .truncate()
                                    .child(m.display_name.clone()),
                            ),
                    );
                if cards {
                    video_area = video_area.child(card);
                } else {
                    missing = missing.child(card);
                }
            }
        }
        let video_area = if inline {
            video_area
                .flex_none()
                .w(px(call_pair_width(card_width)))
                .into_any_element()
        } else if cards {
            div()
                .id("call-people")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(video_area.flex_none().min_h_full())
                .into_any_element()
        } else if group && self.phone.first_minutes && !absent.is_empty() {
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(video_area)
                .child(
                    div()
                        .id("call-side")
                        .w(px(pal
                            .metrics
                            .get(Metric::CardWidth)
                            .max(pal.metrics.get(Metric::CallAvatar) + 24.)
                            + 12.))
                        .overflow_y_scroll()
                        .child(missing),
                )
                .into_any_element()
        } else {
            video_area.into_any_element()
        };
        let controls = self.call_controls(Some(chat), false, pal, cx);
        let min_people = pal.metrics.get(Metric::CardHeight).max(
            pal.metrics.get(Metric::CallAvatar) + pal.metrics.get(Metric::Participant) * 1.5 + 65.,
        );
        let min_stage = if cards { min_people } else { 112. };
        let mut wrapper = div()
            .bg(pal.surface)
            .p(px(CALL_PADDING))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .map(|column| {
                if inline {
                    column
                        .child(
                            stage_top
                                .items_start()
                                .child(video_area)
                                .child(top_right.flex_1().min_w_0().justify_end()),
                        )
                        .child(div().flex_1())
                } else {
                    column.child(stage_top.child(top_right)).child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h(px(min_stage))
                            .overflow_hidden()
                            .child(video_area),
                    )
                }
            })
            .child(controls);

        if self.call_fullscreen {
            wrapper = wrapper.flex_1().min_h_0();
        } else {
            let height = self.phone.stage_height.clone();
            let fit_people = inline
                && !self.phone.stage_resized
                && self.call_stage_height == seika_core::config::default_call_stage_height();
            wrapper = wrapper
                .when(!fit_people, |d| d.min_h(px(self.call_stage_height)))
                .flex_shrink_0()
                .on_children_prepainted(move |children, _, _| {
                    // Start the next drag at the visible divider, even if the controls wrapped.
                    if let (Some(first), Some(last)) = (children.first(), children.last()) {
                        height.set(f32::from(last.bottom() - first.top()) + 32.);
                    }
                });
        }
        wrapper
    }

    pub(crate) fn redial_target(&self, chat: Option<&ChatSummary>) -> Option<uuid::Uuid> {
        chat.filter(|chat| chat.kind != "group" && !self.phone.answered)
            .filter(|_| {
                self.active_call
                    .as_ref()
                    .is_some_and(|c| c.started_by == self.session.as_ref().map(|s| s.user.id))
            })
            .and_then(|chat| {
                self.absent_members(chat)
                    .first()
                    .map(|target| target.user_id)
            })
    }

    pub(crate) fn call_controls(
        &self,
        chat: Option<&ChatSummary>,
        compact: bool,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let side = if compact { call_window::BUTTON } else { 48. };
        let scale = if compact { call_window::ICON_SCALE } else { 1. };
        let owns_menu = compact == self.phone.panel_focused;
        let stop = self.stop_target().is_some();
        let mic_on = self.call_snapshot.mic_enabled;
        let cam_on = self.call_snapshot.cam_enabled;
        let screen_on = self.call_snapshot.screen_sharing;
        let call_vol = self.audio.call_volume_percent.min(200);

        let mut presets = None;
        let mut controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .map(|d| {
                if compact {
                    d.flex_1()
                        .min_w_0()
                        .justify_between()
                        .gap(px(call_window::KEY_GAP))
                        .py(px((call_window::TOOLBAR - side) / 2.))
                        .px(px(call_window::PILL_INSET))
                        .rounded(px(call_window::TOOLBAR / 2.))
                        .bg(pal.surface_alt)
                } else {
                    d.gap(px(10.)).flex_shrink_0()
                }
            })
            // 1. Microphone icon button (normal when on, red + top-left-to-bottom-right slash when off)
            .child(
                div()
                    .id("stage-btn-mic")
                    .aria_label(self.i18n.t(25).to_owned())
                    .w(px(side))
                    .h(px(side))
                    .rounded_full()
                    .bg(if mic_on {
                        pal.surface_alt
                    } else {
                        pal.surface.blend(pal.danger.opacity(0.13))
                    })
                    .hover(|s| s.bg(pal.soft))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .relative()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.press_device(Kind::Input);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.release_device(Kind::Input);
                            cx.notify();
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| {
                            if matches!(this.hardware.hold, Some((Kind::Input, _))) {
                                this.hardware.hold = None;
                            }
                        }),
                    )
                    .when(
                        owns_menu
                            && self.menus.devices.visible() == Some(Kind::Input)
                            && (compact || self.chat_unobstructed()),
                        |b| b.child(self.stage_devices(Kind::Input, pal, cx)),
                    )
                    .child(scaled_mic_icon(
                        scale,
                        !mic_on,
                        if mic_on { pal.text } else { pal.danger },
                    )),
            )
            // 2. Webcam icon button (normal off, accent on)
            .when(self.hardware.has_camera(), |el| {
                el.child(
                    div()
                        .id("stage-btn-cam")
                        .aria_label(self.i18n.t(261).to_owned())
                        .w(px(side))
                        .h(px(side))
                        .rounded_full()
                        .bg(if cam_on { pal.accent } else { pal.surface_alt })
                        .hover(|s| s.bg(if cam_on { pal.accent } else { pal.soft }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .relative()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.press_device(Kind::Camera);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.release_device(Kind::Camera);
                                cx.notify();
                            }),
                        )
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(|this, _, _, _| {
                                if matches!(this.hardware.hold, Some((Kind::Camera, _))) {
                                    this.hardware.hold = None;
                                }
                            }),
                        )
                        .when(
                            owns_menu
                                && self.menus.devices.visible() == Some(Kind::Camera)
                                && (compact || self.chat_unobstructed()),
                            |b| b.child(self.stage_devices(Kind::Camera, pal, cx)),
                        )
                        .child(render_webcam_icon(
                            scale,
                            if cam_on { pal.accent_text } else { pal.text },
                        )),
                )
            })
            // 3. Screen share monitor icon button (normal off, accent on)
            .child(
                div()
                    .id("stage-btn-screen")
                    .aria_label(self.i18n.t(22).to_owned())
                    .w(px(side))
                    .h(px(side))
                    .rounded_full()
                    .bg(if screen_on {
                        pal.accent
                    } else {
                        pal.surface_alt
                    })
                    .hover(|s| {
                        s.bg(if screen_on {
                            pal.accent
                        } else {
                            pal.item_hover
                        })
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menus.call.close();
                        this.toggle_screen_share();
                        if compact && this.active_modal == Some(ActiveModal::ScreenShare) {
                            let main = this.main_window;
                            cx.defer(move |cx| {
                                let _ = main.update(cx, |_, w, _| w.activate_window());
                            });
                        }
                        cx.notify();
                    }))
                    .child(render_screen_icon(
                        scale,
                        if screen_on { pal.accent_text } else { pal.text },
                    )),
            );

        // 4. Resolution & FPS dropdown badges — visible ONLY to the streamer while streaming
        if screen_on {
            let res_open = owns_menu && self.menus.call.visible() == Some(CallPopover::Resolution);
            let res_label = self.screen_preset_short_label(self.screen_preset);
            let mut res_anchor = div()
                .relative()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    div()
                        .id("stage-badge-res")
                        .min_h(px(if compact {
                            call_window::PRESET_HEIGHT
                        } else {
                            34.
                        }))
                        .py(px(if compact { 3. } else { 6. }))
                        .flex_shrink_0()
                        .px(px(11.0))
                        .rounded(px(17.0))
                        .bg(if res_open {
                            pal.accent
                        } else {
                            pal.surface_alt
                        })
                        .hover(|s| s.bg(if res_open { pal.accent } else { pal.soft }))
                        .text_size(px(pal.metrics.get(Metric::Preset)))
                        .text_color(if res_open { pal.accent_text } else { pal.text })
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.menus.call.toggle(CallPopover::Resolution);
                            cx.notify();
                        }))
                        .child(res_label),
                );
            if res_open {
                let mut menu = div()
                    .occlude()
                    .absolute()
                    .map(|d| {
                        if compact {
                            d.top(px(call_window::PRESET_HEIGHT + 6.) - self.menus.call.shift())
                        } else {
                            d.bottom(px(42.) - self.menus.call.shift())
                        }
                    })
                    .map(|menu| self.menus.call.paint(menu))
                    .left_0()
                    .min_w(px(96.0))
                    .p(px(4.0))
                    .rounded(px(8.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .flex()
                    .flex_col()
                    .gap(px(2.0));
                for preset in [
                    ScreenQualityPreset::Low,
                    ScreenQualityPreset::Medium,
                    ScreenQualityPreset::High,
                    ScreenQualityPreset::Original,
                ] {
                    let active = self.screen_preset == preset;
                    let label = self.screen_preset_short_label(preset);
                    menu = menu.child(
                        div()
                            .id(SharedString::from(format!("stage-res-opt-{}", preset.id())))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(if active { pal.accent } else { pal.surface })
                            .hover(|s| s.bg(if active { pal.accent } else { pal.soft }))
                            .text_size(px(pal.metrics.get(Metric::Preset)))
                            .text_color(if active { pal.accent_text } else { pal.text })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_screen_preset(preset);
                                this.menus.call.close();
                                cx.notify();
                            }))
                            .child(label),
                    );
                }
                res_anchor = res_anchor.child(menu);
            }

            let fps_open = owns_menu && self.menus.call.visible() == Some(CallPopover::Fps);
            let fps_label = format!("{}", self.screen_fps);
            let mut fps_anchor = div()
                .relative()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    div()
                        .id("stage-badge-fps")
                        .min_h(px(if compact {
                            call_window::PRESET_HEIGHT
                        } else {
                            34.
                        }))
                        .py(px(if compact { 3. } else { 6. }))
                        .flex_shrink_0()
                        .min_w(px(42.0))
                        .px(px(10.0))
                        .rounded(px(17.0))
                        .bg(if fps_open {
                            pal.accent
                        } else {
                            pal.surface_alt
                        })
                        .hover(|s| s.bg(if fps_open { pal.accent } else { pal.soft }))
                        .text_size(px(pal.metrics.get(Metric::Preset)))
                        .text_color(if fps_open { pal.accent_text } else { pal.text })
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.menus.call.toggle(CallPopover::Fps);
                            cx.notify();
                        }))
                        .child(fps_label),
                );
            if fps_open {
                let mut menu = div()
                    .occlude()
                    .absolute()
                    .map(|d| {
                        if compact {
                            d.top(px(call_window::PRESET_HEIGHT + 6.) - self.menus.call.shift())
                        } else {
                            d.bottom(px(42.) - self.menus.call.shift())
                        }
                    })
                    .map(|menu| self.menus.call.paint(menu))
                    .left_0()
                    .min_w(px(64.0))
                    .p(px(4.0))
                    .rounded(px(8.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .flex()
                    .flex_col()
                    .gap(px(2.0));
                for fps in [30u32, 60, 120, 144] {
                    let active = self.screen_fps == fps;
                    menu = menu.child(
                        div()
                            .id(SharedString::from(format!("stage-fps-opt-{fps}")))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(if active { pal.accent } else { pal.surface })
                            .hover(|s| s.bg(if active { pal.accent } else { pal.soft }))
                            .text_size(px(pal.metrics.get(Metric::Preset)))
                            .text_color(if active { pal.accent_text } else { pal.text })
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_screen_fps(fps);
                                this.menus.call.close();
                                cx.notify();
                            }))
                            .child(format!("{fps}")),
                    );
                }
                fps_anchor = fps_anchor.child(menu);
            }

            if compact {
                presets = Some(
                    div()
                        .flex()
                        .gap(px(8.))
                        .justify_center()
                        .child(res_anchor)
                        .child(fps_anchor),
                );
            } else {
                controls = controls.child(res_anchor).child(fps_anchor);
            }
        }

        // 5. Voice volume (0%..200%). Call displays its slider in the header.
        let vol_open = owns_menu && self.menus.call.visible() == Some(CallPopover::Volume);
        let mut speaker_anchor = div()
            .relative()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .id("stage-btn-speaker")
                    .aria_label(self.i18n.t(401).to_string())
                    .w(px(side))
                    .h(px(side))
                    .rounded_full()
                    .bg(if vol_open {
                        pal.accent
                    } else {
                        pal.surface_alt
                    })
                    .hover(|s| s.bg(if vol_open { pal.accent } else { pal.soft }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .relative()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.press_device(Kind::Output);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.release_device(Kind::Output);
                            cx.notify();
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| {
                            if matches!(this.hardware.hold, Some((Kind::Output, _))) {
                                this.hardware.hold = None;
                            }
                        }),
                    )
                    .when(
                        owns_menu
                            && self.menus.devices.visible() == Some(Kind::Output)
                            && (compact || self.chat_unobstructed()),
                        |b| b.child(self.stage_devices(Kind::Output, pal, cx)),
                    )
                    .child(scaled_speaker_icon(
                        scale,
                        call_vol == 0,
                        if vol_open { pal.accent_text } else { pal.text },
                    )),
            );

        if vol_open && !compact {
            speaker_anchor = speaker_anchor.child(self.volume_slider(
                SliderKind::CallVolume,
                call_vol,
                side,
                pal,
                cx,
            ));
        }
        controls = controls.child(speaker_anchor);
        if let Some(id) = self.stop_target().and_then(|id| id.parse().ok()) {
            controls = controls.child(self.stream_button(id, side, compact, pal, cx));
        }

        if stop {
            controls = controls.child(
                div()
                    .id("stage-stop-screen")
                    .relative()
                    .aria_label(self.i18n.t(145).to_string())
                    .size(px(side))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(if compact {
                        pal.surface.blend(pal.danger.opacity(0.13))
                    } else {
                        rgb(0xcf3e50)
                    })
                    .hover(move |s| {
                        s.bg(if compact {
                            pal.surface.blend(pal.danger.opacity(0.25))
                        } else {
                            rgb(0xb72d43)
                        })
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.stop_hold = this
                                .stop_target()
                                .map(|id| (id.to_owned(), std::time::Instant::now()));
                            cx.notify();
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.stop_hold = None;
                            cx.notify();
                        }),
                    )
                    .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                        if !*inside {
                            this.stop_hold = None;
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if let Some((id, start)) = this.stop_hold.take()
                                && this.stop_target() == Some(&id)
                            {
                                if start.elapsed().as_millis() >= 1500 {
                                    this.leave_active_call();
                                } else {
                                    this.stop_or_hide_remote_screen(id);
                                }
                            }
                            cx.notify();
                        }),
                    )
                    .child(render_screen_icon(
                        scale,
                        if compact { pal.danger } else { rgb(0xffffff) },
                    ))
                    .child(render_stop_ring(
                        if compact { pal.danger } else { rgb(0xffffff) },
                        self.stop_hold
                            .as_ref()
                            .map_or(0., |(_, t)| t.elapsed().as_secs_f32() / 1.5),
                    )),
            );
        }
        let hangup = div()
            .id("stage-btn-hangup")
            .aria_label(self.i18n.t(21).to_owned())
            .w(px(if compact { call_window::HANGUP } else { 76. }))
            .h(px(if compact { call_window::TOOLBAR } else { 48. }))
            .flex_shrink_0()
            .rounded_full()
            .bg(rgb(0xcf3e50))
            .hover(|s| s.bg(rgb(0xb72d43)))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.leave_active_call();
                cx.notify();
            }))
            .child(render_hangup(scale));

        let ring = self.redial_target(chat);
        if !compact {
            return controls.child(hangup).when_some(ring, |row, user| {
                row.child(self.ring_button(user, false, cx))
            });
        }
        let group = controls.when_some(ring, |group, user| {
            group.child(self.ring_button(user, true, cx))
        });
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(call_window::GAP))
            .child(
                div()
                    .flex()
                    .w_full()
                    .items_center()
                    .gap(px(call_window::GAP))
                    .child(group)
                    .child(hangup),
            )
            .children(presets)
    }

    fn stream_button(
        &self,
        id: uuid::Uuid,
        side: f32,
        compact: bool,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let volume = self.stream_volumes.get(&id.to_string());
        let target = CallPopover::StreamVolume(id);
        let open = compact == self.phone.panel_focused && self.menus.call.visible() == Some(target);
        div()
            .relative()
            .flex_shrink_0()
            .size(px(side))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id(SharedString::from(format!("stream-volume-{id}")))
                    .aria_label(self.i18n.t(402).to_string())
                    .size_full()
                    .rounded_full()
                    .bg(if open { pal.accent } else { pal.surface_alt })
                    .hover(|style| style.bg(if open { pal.accent } else { pal.item_hover }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menus.devices.close();
                        this.menus.call.toggle(target);
                        cx.notify();
                    }))
                    .child(scaled_monitor_icon(
                        if compact { call_window::ICON_SCALE } else { 1. },
                        if open { pal.accent_text } else { pal.text },
                        Some(volume == 0),
                    )),
            )
            .when(open && !compact, |d| {
                d.child(self.volume_slider(SliderKind::StreamVolume(id), volume, side, pal, cx))
            })
    }

    fn volume_slider(
        &self,
        kind: SliderKind,
        call_vol: u16,
        side: f32,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let vol_ratio = f32::from(call_vol) / 200.;
        let width = (pal.metrics.get(Metric::Volume) * 3.4 + 12.).max(52.);
        let slider_bounds = self.slider_bounds.clone();
        let fill_color = pal.accent;
        let track_color = pal.border;
        let thumb_border = pal.surface;

        gpui::deferred(
            div()
                .occlude()
                .absolute()
                .bottom(px(side + 6.) - self.menus.call.shift())
                .map(|slider| self.menus.call.paint(slider))
                .left(px((side - width) / 2.))
                .w(px(width))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_move(cx.listener(move |app, ev: &gpui::MouseMoveEvent, _, cx| {
                    if app.dragging_slider == Some(kind)
                        && ev.pressed_button == Some(MouseButton::Left)
                    {
                        app.update_slider_from_pos(kind, ev.position);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |app, ev: &gpui::MouseUpEvent, _, cx| {
                        if app.dragging_slider == Some(kind) {
                            app.dragging_slider = None;
                            app.update_slider_from_pos(kind, ev.position);
                            let _ = app.config.save();
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }),
                )
                .py(px(10.0))
                .px(px(6.0))
                .rounded(px(17.0))
                .shadow_md()
                .bg(pal.surface)
                .border_1()
                .border_color(pal.border)
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(pal.metrics.get(Metric::Volume)))
                        .text_color(pal.text)
                        .child(format!("{call_vol}%")),
                )
                .child(
                    div()
                        .id("stage-vertical-volume-slider")
                        .w(px(32.0))
                        .h(px(124.0))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                this.handle_slider_mouse_down(kind, ev, cx);
                            }),
                        )
                        .child(
                            canvas(
                                |_, _, _| {},
                                move |bounds, _, window, _| {
                                    let thumb_r = 7.5f32;
                                    let left: f32 = bounds.origin.x.into();
                                    let top: f32 = bounds.origin.y.into();
                                    let full_w: f32 = bounds.size.width.into();
                                    let full_h: f32 = bounds.size.height.into();
                                    let center_x = left + full_w * 0.5;
                                    let track_top = top + thumb_r;
                                    let track_h = (full_h - thumb_r * 2.0).max(1.0);

                                    slider_bounds.borrow_mut().insert(
                                        kind,
                                        Bounds::new(
                                            point(bounds.origin.x, px(track_top)),
                                            size(bounds.size.width, px(track_h)),
                                        ),
                                    );

                                    // Full vertical rail
                                    window.paint_quad(
                                        fill(
                                            Bounds::new(
                                                point(px(center_x - 2.0), px(track_top)),
                                                size(px(4.0), px(track_h)),
                                            ),
                                            track_color,
                                        )
                                        .corner_radii(px(2.0)),
                                    );

                                    // Active bottom-up fill
                                    let fill_h = (track_h * vol_ratio.clamp(0.0, 1.0)).max(0.0);
                                    let thumb_cy = track_top + track_h - fill_h;
                                    if fill_h > 0.5 {
                                        window.paint_quad(
                                            fill(
                                                Bounds::new(
                                                    point(px(center_x - 2.0), px(thumb_cy)),
                                                    size(px(4.0), px(fill_h)),
                                                ),
                                                fill_color,
                                            )
                                            .corner_radii(px(2.0)),
                                        );
                                    }

                                    // Round draggable thumb
                                    window.paint_quad(quad(
                                        Bounds::new(
                                            point(px(center_x - thumb_r), px(thumb_cy - thumb_r)),
                                            size(px(thumb_r * 2.0), px(thumb_r * 2.0)),
                                        ),
                                        px(thumb_r),
                                        fill_color,
                                        Edges::all(px(2.0)),
                                        thumb_border,
                                        BorderStyle::Solid,
                                    ));
                                },
                            )
                            .size_full(),
                        ),
                ),
        )
        .with_priority(2)
    }

    fn member_face(
        &self,
        m: &seika_core::models::ChatMember,
        side: f32,
        pal: Palette,
    ) -> gpui::AnyElement {
        if let Some(avatar) = self.activity.avatars.get(&m.user_id) {
            img(avatar.for_size(side))
                .size(px(side))
                .rounded_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        } else {
            render_avatar_circle(&m.display_name, side, false, false, pal).into_any_element()
        }
    }

    fn render_messages_feed(
        &self,
        chat: &ChatSummary,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let my_id = self.session.as_ref().map(|s| s.user.id);
        let is_group = chat.kind == "group";

        let scroll = &self.messages_scroll_handle;
        let blur = self.blur_chat();
        // Background samples have slightly different bounds. Never write those into the live feed.
        let handle = if blur {
            let copy = gpui::ScrollHandle::new();
            copy.set_offset(scroll.offset());
            copy
        } else {
            scroll.clone()
        };
        let mut feed = div()
            .id("messages-scroll-feed")
            .font_family("Inter")
            .track_scroll(&handle)
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .py(px(crate::feed::PADDING))
            .flex()
            .flex_col()
            .items_center()
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                this.handle_messages_wheel(ev, cx);
            }));

        if self.messages.is_empty() {
            feed = feed.when(!self.chat.loading, |f| {
                f.child(
                    div().flex_1().flex().items_center().justify_center().child(
                        div()
                            .px(px(16.0))
                            .py(px(8.0))
                            .rounded(px(16.0))
                            .bg(pal.surface)
                            .text_color(pal.muted)
                            .text_size(px(pal.metrics.get(Metric::Empty)))
                            .child(self.i18n.t(68).to_string()),
                    ),
                )
            });
            return div()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(feed);
        }

        let msg_query = self.fold.message_search.trim();
        let bounce_y = self.fold.messages_bounce.bounce.value;
        if bounce_y.abs() > 0.1 {
            feed = feed.top(px(bounce_y));
        }

        let today = Local::now().date_naive();
        let mut previous_day = None;
        let side = pal.metrics.get(Metric::MessageAvatar);
        let available = self.chat_width().min(FEED_WIDTH) - 2. * self.feed_padding();
        let show_face = is_group && available >= 360. + side;
        let limit = (available - if show_face { side + 10. } else { 0. })
            .min(available * 0.86)
            .clamp(0., 620.);
        self.chat.rows.borrow_mut().clear();
        let results = self.chat.matches(&self.messages, msg_query);
        let total = results
            .as_ref()
            .map_or(self.messages.len(), |rows| rows.len());
        let mut layout = self.chat.feed.borrow_mut();
        let follow = results.is_none()
            && !self.chat.animating
            && (self.chat.restore
                || !self.fold.messages_bounce.active()
                || !layout.ready(scroll, total));
        let anchor = if let Some(drag) = self.sidebar_drag {
            drag.top
        } else if follow {
            self.reading_position()
        } else {
            layout
                .ready(scroll, total)
                .then(|| layout.top(scroll))
                .flatten()
        };
        let bottom = anchor.is_none() && (self.sidebar_drag.is_some() || follow);
        if bottom {
            handle.scroll_to_bottom();
        }
        let focus = if bottom {
            Some(total.saturating_sub(1))
        } else {
            anchor.map(|(i, _)| i)
        };
        let visible = layout.slice(scroll, total, focus, self.window_height, !blur);
        drop(layout);
        let position = anchor.map(ReadingPosition::new);
        let message = |row: usize| &self.messages[results.as_ref().map_or(row, |rows| rows[row])];
        if let Some(prev) = visible.rows.start.checked_sub(1) {
            previous_day = Some(message(prev).created_at.with_timezone(&Local).date_naive());
        }
        feed = feed.child(div().flex_shrink_0().h(visible.above));
        for row_index in visible.rows {
            let msg = message(row_index);
            let local = msg.created_at.with_timezone(&Local);
            let day = local.date_naive();
            let row = div()
                .w_full()
                .max_w(px(FEED_WIDTH))
                .px(px(self.feed_padding()))
                .py(px(9.))
                .flex()
                .flex_col()
                .gap(px(14.))
                .flex_shrink_0()
                .when(previous_day != Some(day), |row| {
                    let line = || div().flex_1().h(px(1.)).bg(pal.divider);
                    row.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .min_h(px(28.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_size(px(pal.metrics.get(Metric::Time) + 1.))
                            .text_color(pal.muted)
                            .child(line())
                            .child(day_label(&self.i18n, day, today))
                            .child(line()),
                    )
                })
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                    this.handle_messages_wheel(ev, cx);
                    cx.stop_propagation();
                }));
            previous_day = Some(day);
            if let Some(history) = &msg.call_history {
                let stamp = relative_stamp(&self.i18n, history.started_at, today);
                let duration = |t: i64| format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60);
                let outgoing = history.initiator == my_id;
                let (wait, talk, total) = history.durations(Utc::now());
                let label = if history.active {
                    if history.answered || is_group {
                        284
                    } else if outgoing {
                        279
                    } else {
                        278
                    }
                } else if is_group {
                    249
                } else if history.answered {
                    if outgoing { 279 } else { 278 }
                } else if outgoing {
                    245
                } else {
                    246
                };
                let mut details = format!("{} · {}", history.name, stamp);
                if is_group {
                    details.push_str(&format!(" · {}", duration(total)));
                } else if history.answered {
                    details.push_str(&format!(" · {} {}", self.i18n.t(248), duration(talk)));
                } else if !history.active && !outgoing {
                    details.push_str(&format!(" · {} {}", self.i18n.t(247), duration(wait)));
                }
                feed = feed.child(ReadingPosition::row(
                    position.as_ref(),
                    row_index,
                    row.child(
                        div().w_full().flex().justify_center().child(
                            div()
                                .rounded(px(12.))
                                .bg(pal.surface_alt)
                                .p(px(12.))
                                .flex()
                                .gap(px(12.))
                                .items_center()
                                .child(render_handset(
                                    if history.active {
                                        pal.success
                                    } else if history.answered {
                                        pal.text
                                    } else {
                                        pal.danger
                                    },
                                    20.,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .text_size(px(pal.metrics.get(Metric::Message)))
                                        .text_color(pal.text)
                                        .child(self.i18n.t(label).to_string())
                                        .child(
                                            div()
                                                .text_size(px(pal.metrics.get(Metric::Time)))
                                                .text_color(pal.muted)
                                                .child(details),
                                        ),
                                ),
                        ),
                    ),
                ));
                continue;
            }
            let is_mine = msg.sender_user_id.is_some() && msg.sender_user_id == my_id;
            let is_bot = msg.sender_bot_id.is_some();
            let sender = msg
                .sender_name
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    msg.sender_user_id.and_then(|id| {
                        chat.members
                            .iter()
                            .find(|member| member.user_id == id)
                            .map(|member| member.display_name.as_str())
                    })
                })
                .or_else(|| {
                    msg.sender_bot_id.and_then(|id| {
                        chat.bots
                            .iter()
                            .find(|bot| bot.bot_id == id)
                            .map(|bot| bot.name.as_str())
                    })
                })
                .unwrap_or_else(|| self.i18n.t(if is_bot { 81 } else { 417 }));
            let mut time_str = local.format("%H:%M").to_string();
            if msg.edited_at.is_some() {
                time_str = format!("{} · {time_str}", self.i18n.t(293));
            }
            let message_id = msg.id;

            let valid_buttons: Vec<_> = msg
                .buttons
                .iter()
                .filter_map(|b| {
                    let target = ButtonTarget::parse(&b.url, msg, chat, my_id)?;
                    Some((b.sign.clone(), target))
                })
                .collect();
            let has_buttons = !valid_buttons.is_empty();

            let (bg, fg, muted) = if is_mine {
                (pal.bubble_out, pal.bubble_out_text, pal.bubble_out_muted)
            } else {
                (pal.bubble_in, pal.bubble_in_text, pal.bubble_in_muted)
            };
            let mut metadata = div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(5.))
                .text_color(muted)
                .font_weight(gpui::FontWeight::MEDIUM)
                .line_height(px((pal.metrics.get(Metric::Time) + 4.).max(20.)))
                .text_size(px(pal.metrics.get(Metric::Time)))
                .child(div().min_w_0().truncate().child(time_str));
            if is_mine && !chat.is_bot_dm {
                let (mark, read) = crate::app::activity::readers(&chat.members, msg, is_group);
                let id = msg.id;
                let mut status = div()
                    .relative()
                    .id(SharedString::from(format!("read-{id}")))
                    .flex_shrink_0()
                    .child(if mark == "✓✓" || (!is_group && !read.is_empty()) {
                        chat_icon!("check-check", 16., readable_tint(pal.tint, bg, fg))
                    } else {
                        chat_icon!(
                            "check",
                            16.,
                            if read.is_empty() {
                                muted
                            } else {
                                readable_tint(pal.tint, bg, fg)
                            }
                        )
                    });
                if is_group && !read.is_empty() {
                    let ids = read
                        .iter()
                        .filter(|m| m.avatar_url.is_some())
                        .map(|m| m.user_id)
                        .collect::<Vec<_>>();
                    status = status.on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over {
                            this.activity.hover = Some(id);
                            this.load_faces(ids.clone());
                        } else if this.activity.hover == Some(id) {
                            this.activity.hover = None;
                        }
                        cx.notify();
                    }));
                    if self.activity.hover == Some(id) {
                        let mut faces = div()
                            .flex()
                            .flex_wrap()
                            .max_w(px(280.))
                            .gap(px(4.))
                            .p(px(6.))
                            .bg(pal.surface)
                            .rounded(px(16.))
                            .shadow_md();
                        for m in read {
                            faces = faces.child(self.member_face(m, 24., pal));
                        }
                        status =
                            status.child(div().absolute().bottom_full().left_0().child(
                                gpui::deferred(gpui::anchored().child(faces)).with_priority(2),
                            ));
                    }
                }
                metadata = metadata.child(status);
            }

            let header = div()
                .max_w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(11.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(pal.metrics.get(Metric::Author)))
                        .line_height(px(pal.metrics.get(Metric::Author) * 1.35))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(readable_tint(pal.tint, bg, fg))
                        .child(sender.to_owned()),
                )
                .when(is_bot && is_group, |header| {
                    header.child(
                        div()
                            .px(px(4.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(pal.bot_badge)
                            .text_color(on_fill(pal.bot_badge))
                            .text_size(px(pal.metrics.get(Metric::BotTag)))
                            .child("BOT"),
                    )
                });

            let mut content = div()
                .min_w_0()
                .max_w(px(limit))
                .px(px(15.))
                .py(px(10.))
                .rounded(px(20.))
                .when(has_buttons, |d| d.w_full().rounded_b(px(4.)))
                .when(!has_buttons && is_mine, |d| d.rounded_br(px(6.)))
                .when(!has_buttons && !is_mine, |d| d.rounded_bl(px(6.)))
                .bg(bg)
                .border_1()
                .border_color(
                    if self.chat.highlight.is_some_and(|(id, _)| id == message_id) {
                        readable_tint(pal.tint, bg, fg)
                    } else if bg == pal.chat_bg {
                        pal.divider
                    } else {
                        gpui::rgba(0)
                    },
                )
                .flex()
                .flex_col()
                .items_start()
                .gap(px(4.))
                .text_color(fg)
                .when(is_group && !is_mine, |d| d.child(header));

            if let Some(target) = msg.reply {
                let quote = div()
                    .id(SharedString::from(format!("reply-{message_id}")))
                    .rounded(px(13.))
                    .bg(pal.attachment_bg)
                    .border_l_2()
                    .border_color(pal.accent)
                    .px(px(10.))
                    .py(px(6.))
                    .max_w(px(410.))
                    .text_size(px(pal.metrics.get(Metric::Preview)))
                    .text_color(pal.attachment_muted);
                content = content.child(if let Some(q) = &msg.quote {
                    quote
                        .cursor_pointer()
                        .child(
                            div()
                                .truncate()
                                .text_color(pal.attachment_text)
                                .child(q.name.clone()),
                        )
                        .child(div().truncate().child(q.text.clone()))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.jump_to(target);
                            cx.notify();
                        }))
                } else {
                    quote.child(self.i18n.t(294).to_owned())
                });
            }
            let title = msg
                .title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let legacy_caption = matches!(msg.attachments.as_slice(), [file]
                if msg.body.strip_prefix("Uploaded ") == Some(file.filename.as_str()));
            let caption = !legacy_caption && !msg.body.trim().is_empty();
            let image = crate::preview::poster(msg);
            let has_image = image.is_some();
            let title_only = title.is_some()
                && !caption
                && !has_image
                && msg.reply.is_none()
                && msg.attachments.is_empty()
                && msg.shares.is_empty();
            if let Some(title) = title {
                let label = div()
                    .min_w_0()
                    .text_size(px(pal.metrics.get(Metric::Message)))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(fg);
                if title_only {
                    metadata = div()
                        .flex()
                        .min_w_0()
                        .max_w_full()
                        .self_stretch()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(label.truncate().child(title.replace(['\r', '\n'], " ")))
                        .child(metadata.flex_shrink_0());
                } else {
                    content = content.child(label.mb(px(6.)).child(title.to_owned()));
                }
            }
            if let Some(source) = image {
                content = content.child(
                    self.preview(source, format!("msg-img-{}", msg.id), "Poster", cx)
                        .mt(px(4.)),
                );
            }
            if caption {
                content = content.child(
                    self.rich_message(msg.id, &msg.body, bg, fg, pal, cx)
                        .when(has_image, |body| body.mt(px(3.))),
                );
            }

            for (index, att) in msg.attachments.iter().enumerate() {
                if (att.content_type.starts_with("image/")
                    || crate::app::chat::is_photo(&att.filename))
                    && let Some(tile) =
                        self.photo_tile(att, format!("attached-{}-{index}", msg.id), pal, cx)
                {
                    content = content.child(tile);
                    continue;
                }
                if cfg!(feature = "livekit-rtc") && crate::app::voice::is_voice(&att.filename) {
                    content = content.child(
                        div()
                            .w(px(305.))
                            .max_w_full()
                            .px(px(13.0))
                            .py(px(10.0))
                            .rounded(px(16.0))
                            .bg(pal.attachment_bg)
                            .text_color(pal.attachment_text)
                            .child(self.voice_player(
                                crate::app::chat::File::Remote(att.clone()),
                                pal.attachment_text,
                                pal,
                                cx,
                            )),
                    );
                    continue;
                }
                let pending = self.downloading(att.id);
                let mut download = div()
                    .id(SharedString::from(format!("save-{}-{index}", msg.id)))
                    .aria_label(format!("{} {}", self.i18n.t(125), att.filename))
                    .size(px(32.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center();
                if pending {
                    download = download.child("…");
                } else {
                    let attachment = att.clone();
                    download = download
                        .cursor_pointer()
                        .hover(|btn| btn.bg(pal.attachment_text.opacity(0.10)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.save_attachment(&attachment);
                            cx.notify();
                        }))
                        .child(render_file_icon(true, pal.attachment_text));
                }
                content = content.child(
                    div()
                        .max_w_full()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(14.0))
                        .bg(pal.attachment_bg)
                        .text_color(pal.attachment_text)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(16.0))
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(px(5.0))
                                .child(render_file_icon(false, pal.attachment_text))
                                .child(
                                    filename_label(&att.filename)
                                        .max_w(px(220.0))
                                        .text_size(px(pal.metrics.get(Metric::Filename))),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .text_size(px(pal.metrics.get(Metric::Bytes)))
                                        .text_color(pal.attachment_muted)
                                        .child(format_bytes(att.size_bytes)),
                                )
                                .child(download),
                        ),
                );
            }

            for card in &msg.shares {
                content = content.child(self.render_share_card(msg.id, card, pal, cx));
            }

            content = content.child(metadata.when(!title_only, |d| d.self_end()));
            let mut stack = div()
                .min_w_0()
                .max_w(px(limit))
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(content);
            if has_buttons {
                stack = stack.w(px(limit.min(530.)));
                let mut col = div().w_full().min_w_0().flex().flex_col().gap(px(2.0));
                let make_btn = |idx: usize, sign: String, target: ButtonTarget| {
                    div()
                        .id(SharedString::from(format!("bot-btn-{}-{idx}", msg.id)))
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .px(px(11.0))
                        .py(px(7.0))
                        .border_1()
                        .border_color(pal.divider)
                        .bg(pal.attachment_bg)
                        .hover(|s| s.bg(pal.attachment_bg.blend(pal.attachment_text.opacity(0.08))))
                        .text_color(pal.attachment_text)
                        .text_size(px(pal.metrics.get(Metric::BotButton)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| match &target {
                            ButtonTarget::Web(url) => cx.open_url(url),
                            ButtonTarget::File { message, url } => {
                                this.click_local_file(*message, url);
                                cx.notify();
                            }
                        }))
                        .child(div().truncate().child(sign))
                        .child(
                            div()
                                .absolute()
                                .top(px(4.0))
                                .right(px(5.0))
                                .child(render_link_arrow_icon(pal.attachment_text)),
                        )
                };
                if valid_buttons.len() == 1 {
                    let (sign, url) = valid_buttons[0].clone();
                    col = col.child(
                        make_btn(0, sign, url)
                            .w_full()
                            .rounded_t(px(4.0))
                            .rounded_b(px(20.0)),
                    );
                } else if valid_buttons.len() == 2 {
                    let (s0, u0) = valid_buttons[0].clone();
                    let (s1, u1) = valid_buttons[1].clone();
                    col = col.child(
                        div()
                            .w_full()
                            .flex()
                            .gap(px(2.0))
                            .child(
                                make_btn(0, s0, u0)
                                    .rounded_tl(px(4.0))
                                    .rounded_bl(px(20.0))
                                    .rounded_tr(px(0.0))
                                    .rounded_br(px(0.0)),
                            )
                            .child(
                                make_btn(1, s1, u1)
                                    .rounded_tr(px(4.0))
                                    .rounded_br(px(20.0))
                                    .rounded_tl(px(0.0))
                                    .rounded_bl(px(0.0)),
                            ),
                    );
                } else {
                    let mut grid = div().w_full().flex().flex_col().gap(px(4.0)).pt(px(2.0));
                    for (pair_idx, pair) in valid_buttons.chunks(2).enumerate() {
                        let mut btn_row = div().w_full().flex().gap(px(4.0));
                        for (offset, (sign, url)) in pair.iter().enumerate() {
                            btn_row = btn_row.child(
                                make_btn(pair_idx * 2 + offset, sign.clone(), url.clone())
                                    .rounded(px(10.0)),
                            );
                        }
                        grid = grid.child(btn_row);
                    }
                    col = col.child(grid);
                }
                stack = stack.child(col);
            }

            let message = div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap(px(10.))
                .when(is_mine, |d| d.flex_row_reverse())
                .when(show_face, |d| {
                    let face = if is_mine {
                        self.my_avatar_image.as_ref()
                    } else {
                        msg.sender_user_id
                            .and_then(|id| self.activity.avatars.get(&id))
                            .or_else(|| msg.sender_bot_id.and_then(|id| self.bot_avatars.get(&id)))
                    };
                    let avatar = if let Some(avatar) = face {
                        img(avatar.for_size(side))
                            .size(px(side))
                            .rounded_full()
                            .object_fit(ObjectFit::Cover)
                            .flex_shrink_0()
                            .into_any_element()
                    } else {
                        render_avatar_circle(sender, side, false, is_bot, pal).into_any_element()
                    };
                    let online = !is_mine
                        && !is_bot
                        && msg.sender_user_id.is_some_and(|id| {
                            chat.members
                                .iter()
                                .any(|member| member.user_id == id && member.online)
                        });
                    let avatar = div()
                        .relative()
                        .flex_shrink_0()
                        .size(px(side))
                        .child(avatar)
                        .when(online, |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .bottom(px(-1.))
                                    .right(px(-1.))
                                    .size(px(13.))
                                    .rounded_full()
                                    .bg(pal.success)
                                    .border_2()
                                    .border_color(pal.chat_bg),
                            )
                        });
                    d.child(avatar)
                })
                .child(stack.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |app, e: &MouseDownEvent, _, cx| {
                        if app.chat.selection.id != message_id {
                            app.chat.clear_selection();
                        }
                        app.menus
                            .message
                            .show(crate::app::chat::Popup::Message(e.position, message_id));
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ));
            feed = feed.child(ReadingPosition::row(
                position.as_ref(),
                row_index,
                row.child(message),
            ));
        }
        feed = feed.child(div().flex_shrink_0().h(visible.below));

        div()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .relative()
            .flex()
            .flex_col()
            .when(!msg_query.is_empty() && self.chat.more, |view| {
                let label = self.i18n.t(470).to_owned();
                view.child(
                    div()
                        .flex_shrink_0()
                        .p(px(6.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .id("search-older")
                                .max_w_full()
                                .px(px(14.))
                                .py(px(7.))
                                .rounded_full()
                                .bg(pal.surface)
                                .text_color(pal.text)
                                .text_size(px(pal.metrics.get(Metric::Time) + 1.))
                                .aria_label(label.clone())
                                .truncate()
                                .when(!self.chat.loading, |button| {
                                    button
                                        .cursor_pointer()
                                        .hover(|style| style.bg(pal.item_hover))
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.search_older();
                                            cx.notify();
                                        }))
                                })
                                .child(if self.chat.loading {
                                    "…".to_owned()
                                } else {
                                    label
                                }),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .flex()
                    .flex_col()
                    .when_some(position, |view, pos| view.child(pos.before_feed(handle)))
                    .child(feed),
            )
            .when(previous_day.is_none() && !msg_query.is_empty(), |view| {
                view.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(pal.metrics.get(Metric::Empty)))
                        .text_color(pal.muted)
                        .child(self.i18n.t(449).to_owned()),
                )
            })
    }

    pub(super) fn voice_player(
        &self,
        file: crate::app::chat::File,
        fg: gpui::Rgba,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let name = crate::app::voice::key(&file);
        let active = self.chat.voice.playing(&name);
        let shape = self.chat.waves.shapes.get(&name).copied().flatten();
        let wave_color = match &file {
            crate::app::chat::File::Remote(_) => {
                crate::theme::readable_tint(pal.tint, pal.attachment_bg, fg)
            }
            _ => pal.tint,
        };
        let visible = self.chat.waves.visible.clone();
        let fetch = file.clone();
        let (paused, elapsed, speed) = {
            let c = self.chat.voice.control.lock().unwrap();
            (c.paused, c.elapsed_ms, c.speed.max(10))
        };
        let duration = shape.map_or(0, |s| s.duration_ms);
        let seconds = if active {
            elapsed / 1000
        } else {
            duration.div_ceil(1000)
        };
        let ratio = if active {
            elapsed as f32 / duration.max(1) as f32
        } else {
            0.
        };
        let mut row = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .text_color(fg);
        let source = file.clone();
        row = row.child(
            div()
                .id(SharedString::from(format!("voice-play-{name}")))
                .size(px(44.))
                .rounded_full()
                .bg(pal.accent)
                .text_color(pal.accent_text)
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .cursor_pointer()
                .aria_label(self.i18n.t(315).to_string())
                .child(if active && !paused {
                    chat_icon!("pause", 20., pal.accent_text)
                } else {
                    chat_icon!("play", 20., pal.accent_text)
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    cx.stop_propagation();
                    app.play_voice(source.clone());
                    cx.notify();
                })),
        );
        let bounds = std::rc::Rc::new(std::cell::Cell::new((0f32, 1f32)));
        let area = bounds.clone();
        let source = file.clone();
        let wave = div()
            .id(SharedString::from(format!("wave-{name}")))
            .w_full()
            .min_w_0()
            .h(px(32.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if duration == 0 {
                        return;
                    }
                    if !active {
                        app.play_voice(source.clone())
                    }
                    let (x, w) = area.get();
                    app.chat.waves.dragging = Some((x, w, duration));
                    app.seek_voice(ev.position.x);
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |rect, _, window, _| {
                        let left = f32::from(rect.origin.x);
                        let width = f32::from(rect.size.width);
                        bounds.set((left, width));
                        let Some(shape) = shape else {
                            if rect.intersects(&window.content_mask().bounds) {
                                visible
                                    .borrow_mut()
                                    .insert(crate::app::voice::key(&fetch), fetch.clone());
                            }
                            return;
                        };
                        for (i, peak) in shape.peaks.iter().enumerate() {
                            let top = rect.origin.y + rect.size.height * 0.5;
                            let h = 3. + f32::from(*peak) / 255. * 25.;
                            let mut color = wave_color;
                            if i as f32 >= ratio * 40. {
                                color.a *= 0.42;
                            }
                            window.paint_quad(
                                fill(
                                    Bounds::new(
                                        point(px(left + width * i as f32 / 40.), top - px(h / 2.)),
                                        size(px((width / 40. - 2.).max(1.)), px(h)),
                                    ),
                                    color,
                                )
                                .corner_radii(px(2.)),
                            );
                        }
                    },
                )
                .size_full(),
            );
        row = row.child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .child(wave)
                .child(
                    div()
                        .flex()
                        .gap(px(14.))
                        .min_h(px(20.))
                        .text_size(px(self.metrics.get(Metric::Time)))
                        .child(if shape.is_none() {
                            self.i18n.t(315).to_string()
                        } else {
                            format!("{}:{:02}", seconds / 60, seconds % 60)
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("voice-speed-{name}")))
                                .cursor_pointer()
                                .text_color(wave_color)
                                .child(format!("{}×", speed as f32 / 10.))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    cx.stop_propagation();
                                    let mut c = app.chat.voice.control.lock().unwrap();
                                    c.speed = match c.speed {
                                        15 => 20,
                                        20 => 10,
                                        _ => 15,
                                    };
                                    cx.notify();
                                })),
                        ),
                ),
        );
        if let crate::app::chat::File::Remote(att) = file {
            row = row.child(
                div()
                    .id(SharedString::from(format!("voice-save-{}", att.id)))
                    .cursor_pointer()
                    .aria_label(self.i18n.t(125).to_string())
                    .child(render_file_icon(true, fg))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.stop_propagation();
                        app.save_attachment(&att);
                        cx.notify();
                    })),
            );
        }
        row
    }
    fn render_composer(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let record = self.can_record_voice();
        div()
            .relative()
            .flex_shrink_0()
            .p(px(8.))
            .flex()
            .items_end()
            .gap(px(if self.chat_width() < 500. { 3. } else { 9. }))
            .when(self.menus.attachments.visible().is_some(), |el| {
                el.child(self.render_composer_plus_menu(pal, cx))
            })
            .when(self.menus.emoji.visible().is_some(), |el| {
                el.child(self.render_emoji_picker(pal, cx))
            })
            .child(
                div()
                    .id("btn-composer-attach")
                    .flex_shrink_0()
                    .aria_label(self.i18n.t(33).to_owned())
                    .size(px(44.))
                    .text_color(pal.muted)
                    .hover(|s| s.text_color(pal.text))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.active_field == ActiveField::EmojiSearch {
                            this.active_field = ActiveField::None;
                        }
                        this.menus.emoji.close();
                        this.menus.attachments.toggle(());
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child(render_clip_icon(
                        pal.muted,
                        pal.metrics.get(Metric::ComposerButton),
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.render_draft_input(pal, cx)),
            )
            .child(
                div()
                    .id("btn-composer-emoji")
                    .size(px(44.))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(if self.menus.emoji.visible().is_some() {
                        pal.item_hover
                    } else {
                        gpui::rgba(0x00000000)
                    })
                    .hover(|s| s.bg(pal.item_hover))
                    .text_size(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menus.attachments.close();
                        this.menus.emoji.toggle(());
                        if this.menus.emoji.active().is_some() {
                            this.fold.emoji_search.clear();
                            this.fold.emoji_scroll.set_offset(point(px(0.), px(0.)));
                        }
                        if this.menus.emoji.active().is_none()
                            && this.active_field == ActiveField::EmojiSearch
                        {
                            this.select_field_end(ActiveField::MessageDraft);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .aria_label(self.i18n.t(390).to_owned())
                    .child(render_smile_icon(pal.muted)),
            )
            .child(
                div()
                    .id("btn-composer-send")
                    .w(px(if self.chat.voice.recording() {
                        72.
                    } else {
                        44.
                    }))
                    .h(px(44.))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(pal.accent)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, _, _, cx| {
                            if record {
                                app.press_voice();
                            }
                            cx.notify();
                        }),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.chat.voice.consume_click() {
                            this.send_current_message();
                        }
                        cx.notify();
                    }))
                    .aria_label(
                        self.i18n
                            .t(if self.busy() {
                                311
                            } else if self.chat.draft.edit.is_some() {
                                83
                            } else if record {
                                408
                            } else {
                                302
                            })
                            .to_string(),
                    )
                    .when(self.busy(), |b| b.text_color(pal.accent_text).child("…"))
                    .when(
                        !self.busy()
                            && !self.chat.voice.recording()
                            && self.chat.draft.edit.is_some(),
                        |b| b.text_color(pal.accent_text).child("✓"),
                    )
                    .when(self.chat.voice.recording(), |b| {
                        b.bg(pal.danger)
                            .text_color(on_fill(pal.danger))
                            .child(self.chat.voice.timer())
                    })
                    .when(
                        !self.busy()
                            && !self.chat.voice.recording()
                            && self.chat.draft.edit.is_none(),
                        |b| {
                            if record {
                                b.child(chat_icon!("mic", 23., pal.accent_text))
                            } else {
                                b.child(render_send_icon(pal.accent_text))
                            }
                        },
                    ),
            )
    }

    pub(crate) fn render_modal_overlay(
        &self,
        modal: ActiveModal,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let editor = modal == ActiveModal::AddAccount
            || (modal == ActiveModal::Settings && self.hardware.editing);
        let title = match modal {
            ActiveModal::NewDm => self.i18n.t(13).to_string(),
            ActiveModal::NewGroup => self.i18n.t(14).to_string(),
            ActiveModal::GroupInfo => self.i18n.t(67).to_string(),
            ActiveModal::Bots => self.i18n.t(43).to_string(),
            ActiveModal::BotProfile => self.i18n.t(88).to_string(),
            ActiveModal::AddAccount => self.account_form_title(),
            ActiveModal::Settings => self.i18n.t(if editor { 265 } else { 18 }).to_string(),
            ActiveModal::Profile => self
                .i18n
                .t(if self.editing_profile { 82 } else { 420 })
                .to_string(),
            ActiveModal::PeerProfile => self.i18n.t(82).to_string(),
            ActiveModal::ScreenShare => self.i18n.t(106).to_string(),
        };

        let body = match modal {
            ActiveModal::NewDm => self.render_modal_new_dm(pal, cx).into_any_element(),
            ActiveModal::NewGroup => self.render_modal_new_group(pal, cx).into_any_element(),
            ActiveModal::GroupInfo => self.render_modal_group_info(pal, cx).into_any_element(),
            ActiveModal::Bots => self.render_modal_bots(pal, cx).into_any_element(),
            ActiveModal::BotProfile => self.render_modal_bot_profile(pal, cx).into_any_element(),
            ActiveModal::AddAccount => self
                .auth_form(div().flex().flex_col(), pal, cx)
                .into_any_element(),
            ActiveModal::Settings => self.render_modal_settings(pal, cx).into_any_element(),
            ActiveModal::Profile if !self.editing_profile => {
                self.account_summary(pal, cx).into_any_element()
            }
            ActiveModal::Profile => self.render_modal_profile(pal, cx).into_any_element(),
            ActiveModal::PeerProfile => self.render_peer_profile(pal, cx).into_any_element(),
            ActiveModal::ScreenShare => self.render_modal_screen_share(pal, cx).into_any_element(),
        };

        let settings = matches!(modal, ActiveModal::Settings | ActiveModal::AddAccount);
        let account = modal == ActiveModal::Profile && !self.editing_profile;
        let (scale, reveal) = if settings {
            self.prefs.popup.frame()
        } else {
            self.modal_motion.frame()
        };
        let card_width = if account {
            px(436.)
        } else if modal == ActiveModal::ScreenShare {
            px(480.)
        } else {
            px(520.)
        };

        let header = div()
            .pl(px(23.))
            .pr(px(70.))
            .min_h(px(68. * scale))
            .flex()
            .items_center()
            .child(
                div()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_size(px(pal.metrics.get(Metric::Dialog).max(21.)))
                    .text_color(pal.text)
                    .child(title),
            );

        let header = header.flex_shrink_0().when(settings, |b| {
            b.cursor_move().on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, ev: &MouseDownEvent, _, _| {
                    app.prefs.drag = Some(ev.position);
                }),
            )
        });
        let content_area = if settings && !editor {
            self.preferences_layout(pal, body, cx).into_any_element()
        } else {
            div()
                .id(if settings {
                    "settings-scroll"
                } else {
                    "modal-scroll-body"
                })
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(20.0))
                .py(px(if account {
                    (20. + (scale - 1.) * 116.).max(0.)
                } else {
                    20.
                }))
                .child(body)
                .into_any_element()
        };
        let settings_radius = px(20.);
        let card = div()
            .id("modal-card")
            .relative()
            .occlude()
            .opacity(reveal)
            .when(settings, |d| {
                let fraction = gpui::relative(scale);
                d.w(fraction).h(fraction).rounded(settings_radius)
            })
            .when(!settings, |d| {
                d.w(card_width * scale)
                    .max_w(gpui::relative(0.96))
                    .max_h(gpui::relative(0.94))
                    .rounded(px(18.))
            })
            .bg(pal.surface)
            .border_1()
            .border_color(pal.divider)
            .shadow(vec![gpui::BoxShadow {
                inset: false,
                color: gpui::rgba(0x0b0c2040).into(),
                offset: point(px(0.), px(3.)),
                blur_radius: px(if settings { 9. } else { 20. }),
                spread_radius: px(0.),
            }])
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.prefs.focused = settings;
                    let mut dirty = this.menus.devices.close();
                    if settings {
                        dirty |= this.menus.settings.close();
                    } else {
                        dirty |= this.menus.sharing.close();
                        dirty |= this.menus.audio.close();
                    }
                    if dirty {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
            .when(!settings || editor, |d| d.child(header))
            .child(content_area)
            .child(
                div().absolute().top(px(12.)).right(px(16.)).child(
                    div()
                        .id("btn-modal-close")
                        .size(px(44.))
                        .rounded_full()
                        .bg(pal.surface_alt)
                        .aria_label(self.i18n.t(69).to_owned())
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |d| d.bg(pal.soft))
                        .child(chat_icon!("x", 20., pal.text))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if settings {
                                this.exit_settings_page();
                            } else {
                                this.close_modal();
                            }
                            cx.notify();
                        })),
                ),
            );

        let dim = if account && self.prefs.open {
            self.prefs.backdrop_opacity()
        } else {
            reveal
        };
        let mut backdrop = div()
            .when(settings, |d| {
                let input = self.prefs.input.clone();
                d.on_children_prepainted(move |children, window, _| {
                    if let Some(card) = children.first() {
                        input.fit(window, *card, settings_radius, px(0.));
                    }
                })
            })
            .id(if settings {
                "settings-backdrop"
            } else {
                "modal-backdrop"
            })
            .absolute()
            .inset_0()
            .when(settings, |d| d.p(px(16.)))
            .when(!settings, |d| {
                d.rounded_b(px(pal.window_radius))
                    .bg(pal.modal_backdrop.opacity(dim))
                    .occlude()
            })
            .flex()
            .items_center()
            .justify_center()
            .when(!settings, |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_modal();
                        cx.notify();
                    }),
                )
            })
            .child(card);

        if settings && let Some(target) = self.color_picker_target {
            backdrop = backdrop.child(self.render_color_picker_overlay(target, pal, cx));
        }
        if !settings && let Some(action) = &self.pending_confirm {
            backdrop = backdrop.child(self.render_confirm_overlay(action, pal, cx));
        }

        backdrop.when(
            (settings && (self.prefs.closing() || self.prefs.color_motion.closing()))
                || (!settings && (self.modal_motion.closing() || self.confirm_motion.closing())),
            |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                )
            },
        )
    }

    fn render_modal_new_dm(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let my_id = self.session.as_ref().map(|s| s.user.id);
        let mut col = div().flex().flex_col().gap(px(6.0));
        for u in &self.users {
            if Some(u.id) == my_id || u.is_root {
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
                        pal.metrics.get(Metric::PeopleAvatar),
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
                                    .text_size(px(pal.metrics.get(Metric::People)))
                                    .text_color(pal.text)
                                    .child(u.display_name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(pal.metrics.get(Metric::Login)))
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
                    .id("modal-btn-create-group")
                    .w_full()
                    .min_h(px(44.0))
                    .py(px(6.))
                    .flex_shrink_0()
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
            div()
                .text_size(px(pal.metrics.get(Metric::GroupInfo)))
                .text_color(pal.muted)
                .child(format!("{} ({})", self.i18n.t(76), chat.members.len())),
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
                        pal.metrics.get(Metric::GroupAvatar),
                        m.online,
                        false,
                        pal,
                    ))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::Member)))
                            .text_color(pal.text)
                            .child(format!("{} (@{})", m.display_name, m.username)),
                    ),
            );
        }
        col = col.child(members_box);

        // Quick add user / bot (for owner mode)
        if is_owner {
            let cid = chat.id;
            let current_private = chat.is_private;
            col = col.child(
                div()
                    .id("group-info-private")
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_group_privacy(cid, !current_private);
                        cx.notify();
                    }))
                    .child(fold_ui::render_checkbox(current_private, pal))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::Setting)))
                            .text_color(pal.text)
                            .child(self.i18n.t(349).to_string()),
                    ),
            );
            let candidates: Vec<_> = self
                .users
                .iter()
                .filter(|u| !u.is_root && !chat.members.iter().any(|m| m.user_id == u.id))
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
                            .text_size(px(pal.metrics.get(Metric::GroupInfo)))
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
                            .text_size(px(pal.metrics.get(Metric::GroupInfo)))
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
            let cid = chat.id;
            let current_private = chat.is_private;
            col = col.child(
                div()
                    .id("modal-btn-propose-privacy")
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .bg(pal.surface_alt)
                    .hover(|s| s.bg(pal.item_hover))
                    .border_1()
                    .border_color(pal.border)
                    .text_color(pal.text)
                    .text_size(px(pal.metrics.get(Metric::Poll)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.propose_group_privacy_vote(cid, !current_private);
                        cx.notify();
                    }))
                    .child(
                        self.i18n
                            .t(if current_private { 355 } else { 356 })
                            .to_string(),
                    ),
            );
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::GroupInfo)))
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
                                    .text_size(px(pal.metrics.get(Metric::Poll)))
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
                        .text_size(px(pal.metrics.get(Metric::Poll)))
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
                        .text_size(px(pal.metrics.get(Metric::Poll)))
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
                    .text_size(px(pal.metrics.get(Metric::Poll)))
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
                    .min_h(px(42.0))
                    .py(px(6.))
                    .flex_shrink_0()
                    .rounded(px(8.0))
                    .bg(pal.danger)
                    .text_color(on_fill(pal.danger))
                    .text_size(px(pal.metrics.get(Metric::GroupAction)))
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
        let kind_label = if vote.kind == "change_privacy" {
            self.i18n
                .t(if vote.target_private.unwrap_or(true) {
                    356
                } else {
                    355
                })
                .to_string()
        } else {
            vote.kind.clone()
        };
        let mut card = div()
            .p(px(10.0))
            .rounded(px(8.0))
            .bg(pal.surface_alt)
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(pal.metrics.get(Metric::Poll)))
                    .text_color(pal.text)
                    .child(format!(
                        "{} · {}/{} (need {})",
                        kind_label, vote.yes_votes, vote.total_members, vote.required_yes
                    )),
            );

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
                            .text_color(on_fill(pal.success))
                            .text_size(px(pal.metrics.get(Metric::Poll)))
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
                            .text_color(on_fill(pal.danger))
                            .text_size(px(pal.metrics.get(Metric::Poll)))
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
                        .text_size(px(pal.metrics.get(Metric::Poll)))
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
        let login_raw = self.new_bot_username.trim();
        let login_err = if !login_raw.is_empty()
            && (login_raw.len() > 32
                || !login_raw
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
        {
            Some("a-z, 0-9, -, _")
        } else {
            None
        };

        let side = pal.metrics.get(Metric::CreateAvatar);
        let photo = div()
            .id("modal-bot-pick-avatar")
            .aria_label(self.i18n.t(90).to_owned())
            .size(px(side))
            .flex_shrink_0()
            .rounded_full()
            .bg(pal.soft)
            .cursor_pointer()
            .hover(|s| s.bg(pal.item_hover))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.pick_new_bot_avatar();
                cx.notify();
            }))
            .child(if let Some(preview) = &self.new_bot_avatar_preview {
                img(preview.for_size(side))
                    .size_full()
                    .rounded_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            } else {
                chat_icon!("camera", side * 0.39, pal.tint).into_any_element()
            });
        let name = div().flex().items_center().gap(px(13.)).child(photo).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(pal.metrics.get(Metric::FieldLabel)))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(pal.muted)
                        .child(self.i18n.t(446).to_owned()),
                )
                .child(self.render_compact_input(
                    "modal-bot-name",
                    self.i18n.t(448),
                    &self.new_bot_name,
                    false,
                    ActiveField::BotName,
                    pal,
                    cx,
                )),
        );
        let private = self
            .creation_toggle(445, self.fold.new_bot_private, pal)
            .id("modal-bot-private")
            .on_click(cx.listener(|this, _, _, cx| {
                this.fold.new_bot_private = !this.fold.new_bot_private;
                cx.notify();
            }));
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(name)
            .child(self.render_input_box_validated(
                "modal-bot-username",
                self.i18n.t(425).to_owned(),
                login_err,
                &self.new_bot_username,
                false,
                ActiveField::BotUsername,
                pal,
                cx,
            ))
            .child(
                div()
                    .border_t_1()
                    .border_b_1()
                    .border_color(pal.divider)
                    .py(px(12.))
                    .child(private),
            )
            .child(self.create_button(false, pal, cx));

        if self.bot_key_pending() {
            col = col.child(
                div()
                    .text_color(pal.muted)
                    .child(self.i18n.t(477).to_owned()),
            );
        }
        if let Some(notice) = &self.last_created_bot_token {
            let copy_str = notice.clone();
            col = col.child(
                div()
                    .id("modal-bot-token-copy")
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(pal.badge_bg)
                    .text_color(pal.text)
                    .text_size(px(pal.metrics.get(Metric::BotInfo)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_str.clone()));
                    }))
                    .child(div().truncate().child(notice.clone())),
            );
        }

        if let Some(hook) = &self.last_created_bot_webhook {
            let hook_copy = hook.clone();
            col = col.child(
                div()
                    .id("modal-bot-created-hook-copy")
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(pal.surface_alt)
                    .text_color(pal.muted)
                    .text_size(px(pal.metrics.get(Metric::BotInfo)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(hook_copy.clone()));
                    }))
                    .child(hook.clone()),
            );
        }

        col
    }

    fn render_peer_profile(&self, pal: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let Some(chat) = self
            .chats
            .iter()
            .find(|c| Some(c.id) == self.selected_chat_id)
        else {
            return div();
        };
        let me = self.session.as_ref().map(|s| s.user.id);
        let login = chat
            .members
            .iter()
            .find(|m| Some(m.user_id) != me)
            .map(|p| p.username.clone());
        let name = self.chat_display_title(chat);
        let online = self.chat_is_peer_online(chat);
        let avatar = self.chat_avatar(
            chat,
            &name,
            pal.metrics.get(Metric::ProfileAvatar),
            online.then_some(pal.surface),
            pal,
        );
        self.readonly_profile(avatar, name, login, Some(online), pal, cx)
    }

    fn readonly_profile(
        &self,
        avatar: gpui::AnyElement,
        name: String,
        login: Option<String>,
        online: Option<bool>,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let label = |code| {
            div()
                .text_size(px(pal.metrics.get(Metric::FieldLabel)))
                .text_color(pal.muted)
                .child(self.i18n.t(code).to_owned())
        };
        div()
            .flex()
            .items_center()
            .gap(px(18.))
            .pb(px(10.))
            .child(avatar)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(label(71))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(pal.metrics.get(Metric::BotName)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(name),
                    )
                    .when_some(online, |row, online| {
                        row.child(
                            div()
                                .text_size(px(pal.metrics.get(Metric::Status)))
                                .text_color(if online { pal.online } else { pal.muted })
                                .child(self.i18n.t(if online { 336 } else { 337 }).to_owned()),
                        )
                    })
                    .when_some(login, |row, login| {
                        row.child(label(78).mt(px(7.))).child(
                            div()
                                .id("profile-copy-login")
                                .truncate()
                                .text_size(px(pal.metrics.get(Metric::Login)))
                                .text_color(pal.tint)
                                .cursor_pointer()
                                .child(format!("@{login}"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(login.clone()));
                                })),
                        )
                    }),
            )
    }

    fn render_modal_bot_profile(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(bot) = &self.profile_bot else {
            return div();
        };
        let is_owner = self
            .session
            .as_ref()
            .map(|s| s.user.id == bot.owner_id)
            .unwrap_or(false);
        let bot_avatar_inner = if let Some(avatar) = self.bot_avatars.get(&bot.id) {
            let side = pal.metrics.get(Metric::BotAvatar);
            img(avatar.for_size(side))
                .w(px(side))
                .h(px(side))
                .rounded_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        } else {
            render_avatar_circle(
                &bot.name,
                pal.metrics.get(Metric::BotAvatar),
                false,
                true,
                pal,
            )
            .into_any_element()
        };

        if !is_owner {
            return self.readonly_profile(
                bot_avatar_inner,
                bot.name.clone(),
                Some(bot.username.clone()),
                None,
                pal,
                cx,
            );
        }

        let avatar_btn = div()
            .id("bot-profile-avatar-hover")
            .relative()
            .w(px(pal.metrics.get(Metric::BotAvatar)))
            .h(px(pal.metrics.get(Metric::BotAvatar)))
            .rounded_full()
            .flex_shrink_0()
            .overflow_hidden()
            .cursor_pointer()
            .on_hover(cx.listener(|this, hovered, _, cx| {
                this.avatar_hovered = *hovered;
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.upload_profile_bot_avatar();
                cx.notify();
            }))
            .child(bot_avatar_inner)
            .when(self.avatar_hovered, |el| {
                el.child(render_avatar_plus_overlay())
            });

        let inbound_hook = format!("{}{}", self.config.server_url, bot.webhook_path);
        let inbound_copy = inbound_hook.clone();

        let (token_display, token_copy_opt) = if self.bot_key_pending() {
            (self.i18n.t(477).to_owned(), None)
        } else if let Some(full) = &self.bot_profile_token_notice {
            (full.clone(), Some(full.clone()))
        } else if !bot.token_prefix.is_empty() {
            (format!("{}***", bot.token_prefix), None)
        } else {
            (self.i18n.t(338).to_string(), None)
        };

        let mut token_box = div()
            .id("bot-profile-token-box")
            .flex_1()
            .min_w_0()
            .min_h(px(40.0))
            .px(px(12.0))
            .rounded(px(10.0))
            .bg(if token_copy_opt.is_some() {
                pal.badge_bg
            } else {
                pal.surface_alt
            })
            .border_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .text_size(px(pal.metrics.get(Metric::Token)))
            .text_color(if token_copy_opt.is_some() {
                pal.text
            } else {
                pal.muted
            })
            .overflow_hidden()
            .child(div().truncate().child(token_display));

        if let Some(copy_tok) = token_copy_opt {
            token_box = token_box
                .cursor_pointer()
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_tok.clone()));
                }));
        }

        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(18.0))
                    .child(
                        div()
                            .pt(px(pal.metrics.get(Metric::FieldLabel) * 1.5 + 5.))
                            .child(avatar_btn),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .child(self.render_inline_editable_field(
                                "bot-inline-name",
                                InlineEditField::BotName,
                                ActiveField::BotEditName,
                                self.i18n.t(71).to_string(),
                                &bot.name,
                                &self.bot_edit_name,
                                None,
                                pal,
                                cx,
                            ))
                            .child(self.render_inline_editable_field(
                                "bot-inline-login",
                                InlineEditField::BotUsername,
                                ActiveField::BotEditUsername,
                                self.i18n.t(78).to_string(),
                                &format!("@{}", bot.username),
                                &self.bot_edit_username,
                                Some(bot.username.clone()),
                                pal,
                                cx,
                            )),
                    ),
            )
            .child(div().h(px(1.0)).bg(pal.divider))
            .child({
                let bid = bot.id;
                let current_private = bot.is_private;
                div()
                    .id("bot-profile-private")
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_bot_privacy(bid, !current_private);
                        cx.notify();
                    }))
                    .child(fold_ui::render_checkbox(current_private, pal))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::Setting)))
                            .text_color(pal.text)
                            .child(self.i18n.t(349).to_string()),
                    )
            })
            .child({
                let bid = bot.id;
                let current_crit = bot.critical_push;
                div()
                    .id("bot-profile-critical-push")
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_bot_critical_push(bid, !current_crit);
                        cx.notify();
                    }))
                    .child(fold_ui::render_checkbox(current_crit, pal))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::Setting)))
                            .text_color(pal.text)
                            .child("Critical alerts (bypass mute)"),
                    )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::BotInfo)))
                            .text_color(pal.muted)
                            .child(self.i18n.t(100).to_string()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(token_box)
                            .child(
                                div()
                                    .id("bot-profile-btn-reroll-icon")
                                    .w(px(36.0))
                                    .h(px(36.0))
                                    .rounded(px(18.0))
                                    .flex_shrink_0()
                                    .bg(pal.surface_alt)
                                    .hover(|s| s.bg(pal.item_hover))
                                    .border_1()
                                    .border_color(pal.border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ask_confirmation(ConfirmAction::RerollBotToken);
                                        cx.notify();
                                    }))
                                    .child(render_refresh_circle_icon(pal.text)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::BotInfo)))
                            .text_color(pal.muted)
                            .child(self.i18n.t(91).to_string()),
                    )
                    .child(
                        div()
                            .id("bot-profile-inbound-copy")
                            .w_full()
                            .px(px(12.0))
                            .py(px(10.0))
                            .rounded(px(10.0))
                            .bg(pal.surface_alt)
                            .border_1()
                            .border_color(pal.border)
                            .text_size(px(pal.metrics.get(Metric::BotInfo)))
                            .text_color(pal.muted)
                            .cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    inbound_copy.clone(),
                                ));
                            }))
                            .child(inbound_hook),
                    ),
            )
            .child(div().h(px(1.0)).bg(pal.divider))
            .child(
                div()
                    .id("bot-profile-btn-delete")
                    .w_full()
                    .min_h(px(42.0))
                    .py(px(6.))
                    .flex_shrink_0()
                    .rounded(px(8.0))
                    .bg(pal.danger)
                    .text_color(on_fill(pal.danger))
                    .text_size(px(pal.metrics.get(Metric::BotAction)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ask_confirmation(ConfirmAction::DeleteBot);
                        cx.notify();
                    }))
                    .child(self.i18n.t(89).to_string()),
            )
    }

    fn render_modal_profile(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let (me_name, me_login) = self
            .session
            .as_ref()
            .map(|s| (s.user.display_name.clone(), s.user.username.clone()))
            .unwrap_or_else(|| (seika_core::APP_NAME.to_string(), String::new()));

        let avatar_inner = if let Some(avatar) = &self.my_avatar_image {
            let side = pal.metrics.get(Metric::ProfileAvatar);
            img(avatar.for_size(side))
                .w(px(side))
                .h(px(side))
                .rounded_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        } else {
            render_avatar_circle(
                &me_name,
                pal.metrics.get(Metric::ProfileAvatar),
                false,
                false,
                pal,
            )
            .into_any_element()
        };

        let avatar_btn = div()
            .id("profile-avatar-hover")
            .relative()
            .w(px(pal.metrics.get(Metric::ProfileAvatar)))
            .h(px(pal.metrics.get(Metric::ProfileAvatar)))
            .rounded_full()
            .flex_shrink_0()
            .overflow_hidden()
            .cursor_pointer()
            .on_hover(cx.listener(|this, hovered, _, cx| {
                this.avatar_hovered = *hovered;
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.upload_user_avatar();
                cx.notify();
            }))
            .child(avatar_inner)
            .when(self.avatar_hovered, |el| {
                el.child(render_avatar_plus_overlay())
            });

        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(18.0))
                    .child(
                        div()
                            .pt(px(pal.metrics.get(Metric::FieldLabel) * 1.5 + 5.))
                            .child(avatar_btn),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .child(self.render_inline_editable_field(
                                "profile-inline-name",
                                InlineEditField::ProfileName,
                                ActiveField::ProfileDisplayName,
                                self.i18n.t(71).to_string(),
                                &me_name,
                                &self.profile_name_draft,
                                None,
                                pal,
                                cx,
                            ))
                            .child(self.render_inline_editable_field(
                                "profile-inline-login",
                                InlineEditField::ProfileUsername,
                                ActiveField::ProfileUsername,
                                self.i18n.t(78).to_string(),
                                &format!("@{me_login}"),
                                &self.profile_username_draft,
                                Some(me_login.clone()),
                                pal,
                                cx,
                            )),
                    ),
            )
            .child(div().h(px(1.0)).bg(pal.divider))
            .child(self.gender_picker(false, pal, cx))
            .child(
                div()
                    .id("profile-btn-signout")
                    .w_full()
                    .min_h(px(42.0))
                    .py(px(6.))
                    .flex_shrink_0()
                    .rounded(px(8.0))
                    .bg(pal.danger)
                    .text_color(on_fill(pal.danger))
                    .text_size(px(pal.metrics.get(Metric::ProfileAction)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ask_confirmation(ConfirmAction::SignOut);
                        cx.notify();
                    }))
                    .child(self.i18n.t(51).to_string()),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_inline_editable_field(
        &self,
        id_prefix: &'static str,
        edit_field: InlineEditField,
        active_field: ActiveField,
        label: String,
        display_value: &str,
        draft_value: &str,
        copy_on_click: Option<String>,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_editing = self.editing_inline == Some(edit_field);
        let invalid_hint = if is_editing {
            self.inline_field_validation_hint(edit_field)
        } else {
            None
        };

        let row = if is_editing {
            let right_action = if let Some(hint) = invalid_hint {
                let mut info_wrap = div().relative().flex_shrink_0().child(
                    div()
                        .id(SharedString::from(format!("{id_prefix}-info")))
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_hover(cx.listener(|this, hovered, _, cx| {
                            this.inline_info_open = *hovered;
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.inline_info_open = !this.inline_info_open;
                            cx.notify();
                        }))
                        .child(render_orange_info_icon()),
                );

                if self.inline_info_open {
                    info_wrap = info_wrap.child(
                        div()
                            .occlude()
                            .absolute()
                            .bottom(px(34.0))
                            .right(px(0.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(pal.surface)
                            .border_1()
                            .border_color(rgb(0xf59e0b))
                            .text_size(px(pal.metrics.get(Metric::FieldLabel)))
                            .text_color(pal.text)
                            .whitespace_nowrap()
                            .child(hint.to_string()),
                    );
                }
                info_wrap.into_any_element()
            } else {
                div()
                    .id(SharedString::from(format!("{id_prefix}-save")))
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(14.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.commit_inline_edit();
                        cx.notify();
                    }))
                    .child(render_check_circle_icon(pal.success))
                    .into_any_element()
            };

            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(div().flex_1().min_w_0().child(self.render_compact_input(
                    id_prefix,
                    "",
                    draft_value,
                    false,
                    active_field,
                    pal,
                    cx,
                )))
                .child(
                    div()
                        .id(SharedString::from(format!("{id_prefix}-cancel")))
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(6.0))
                        .flex_shrink_0()
                        .hover(|s| s.bg(pal.surface_alt))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_inline_edit();
                            cx.notify();
                        }))
                        .child(render_cross_canvas(pal.danger)),
                )
                .child(right_action)
        } else {
            let mut val_box = div()
                .id(SharedString::from(format!("{id_prefix}-ro")))
                .flex_1()
                .min_w_0()
                .min_h(px(40.0))
                .px(px(12.0))
                .rounded(px(10.0))
                .bg(pal.surface_alt)
                .border_1()
                .border_color(pal.border)
                .flex()
                .items_center()
                .text_size(px(pal.metrics.get(Metric::ProfileAction)))
                .text_color(pal.text)
                .overflow_hidden()
                .child(div().truncate().child(display_value.to_string()));

            if let Some(copy_str) = copy_on_click {
                val_box = val_box
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_str.clone()));
                    }));
            }

            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(val_box)
                .child(
                    div()
                        .id(SharedString::from(format!("{id_prefix}-edit")))
                        .w(px(32.0))
                        .h(px(32.0))
                        .rounded(px(8.0))
                        .flex_shrink_0()
                        .hover(|s| s.bg(pal.surface_alt))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_inline_edit(edit_field);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }))
                        .child(render_pencil_icon(pal.muted)),
                )
        };

        div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                div()
                    .text_size(px(pal.metrics.get(Metric::FieldLabel)))
                    .text_color(pal.muted)
                    .child(label),
            )
            .child(row)
    }

    fn render_confirm_overlay(
        &self,
        action: &ConfirmAction,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (prompt, confirm_label, is_danger) = match action {
            ConfirmAction::SignOut => (
                self.i18n.t(103).to_string(),
                self.i18n.t(51).to_string(),
                true,
            ),
            ConfirmAction::DeleteBot => (
                self.i18n.t(104).to_string(),
                self.i18n.t(89).to_string(),
                true,
            ),
            ConfirmAction::RerollBotToken => (
                self.i18n.t(105).to_string(),
                self.i18n.t(102).to_string(),
                false,
            ),
            ConfirmAction::OpenLocalFile(_) => (
                self.i18n.t(482).to_string(),
                self.i18n.t(483).to_string(),
                false,
            ),
        };

        let (scale, reveal) = self.confirm_motion.frame();
        let card = div()
            .id("confirm-dialog-card")
            .opacity(reveal)
            .relative()
            .occlude()
            .w(px(if matches!(action, ConfirmAction::OpenLocalFile(_)) {
                420.
            } else {
                340.
            } * scale))
            .max_w(gpui::relative(0.94))
            .max_h(gpui::relative(0.94))
            .p(px(20. * scale))
            .rounded(px(14.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.divider)
            .flex()
            .flex_col()
            .gap(px(18.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .pr(px(26.0))
                    .text_size(px(pal.metrics.get(Metric::Confirmation)))
                    .text_color(pal.text)
                    .child(prompt),
            )
            .when_some(
                match action {
                    ConfirmAction::OpenLocalFile(request) => Some(request),
                    _ => None,
                },
                |card, request| {
                    card.child(
                        div()
                            .id("local-file-details")
                            .min_h_0()
                            .max_h(px(215.))
                            .overflow_y_scroll()
                            .text_size(px(pal.metrics.get(Metric::Menu)))
                            .text_color(pal.text)
                            .child(self.i18n.t_fmt(484, &[("bot", &request.name)]))
                            .child(
                                div()
                                    .mt(px(12.))
                                    .rounded(px(8.))
                                    .p(px(10.))
                                    .bg(pal.surface_alt)
                                    .child(request.path.clone()),
                            ),
                    )
                },
            )
            .child(
                div()
                    .absolute()
                    .top(px(5.0))
                    .right(px(5.0))
                    .child(render_close_cross_btn(
                        "btn-confirm-close",
                        pal,
                        cx.listener(|this, _, _, cx| {
                            this.finish_confirmation(false);
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(
                        div()
                            .id("btn-confirm-cancel")
                            .flex_1()
                            .min_h(px(38.0))
                            .py(px(6.))
                            .flex_shrink_0()
                            .rounded(px(8.0))
                            .bg(pal.surface_alt)
                            .hover(|s| s.bg(pal.item_hover))
                            .text_color(pal.text)
                            .text_size(px(pal.metrics.get(Metric::Action)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.finish_confirmation(false);
                                cx.notify();
                            }))
                            .child(self.i18n.t(101).to_string()),
                    )
                    .child(
                        div()
                            .id("btn-confirm-ok")
                            .flex_1()
                            .min_h(px(38.0))
                            .py(px(6.))
                            .flex_shrink_0()
                            .rounded(px(8.0))
                            .bg(if is_danger { pal.danger } else { pal.accent })
                            .text_color(if is_danger {
                                on_fill(pal.danger)
                            } else {
                                pal.accent_text
                            })
                            .text_size(px(pal.metrics.get(Metric::Action)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.finish_confirmation(true);
                                cx.notify();
                            }))
                            .child(confirm_label),
                    ),
            );

        div()
            .id("confirm-dialog-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .rounded_b(px(pal.window_radius))
            .bg(pal.modal_backdrop.opacity(reveal))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_confirmation(false);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(card)
    }

    fn render_modal_screen_share(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let is_screen = self.screen_share_mode == ScreenShareMode::Screen;
        let is_wayland = self.is_wayland_session();

        let mode_row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .id("screen-mode-screen")
                    .flex_1()
                    .min_h(px(38.0))
                    .py(px(6.))
                    .flex_shrink_0()
                    .rounded(px(8.0))
                    .bg(if is_screen {
                        pal.accent
                    } else {
                        pal.surface_alt
                    })
                    .border_1()
                    .border_color(if is_screen { pal.accent } else { pal.border })
                    .text_size(px(pal.metrics.get(Metric::Share)))
                    .text_color(if is_screen { pal.accent_text } else { pal.text })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_screen_share_mode(ScreenShareMode::Screen);
                        cx.notify();
                    }))
                    .child(self.i18n.t(107).to_string()),
            )
            .child(
                div()
                    .id("screen-mode-window")
                    .flex_1()
                    .min_h(px(38.0))
                    .py(px(6.))
                    .flex_shrink_0()
                    .rounded(px(8.0))
                    .bg(if !is_screen {
                        pal.accent
                    } else {
                        pal.surface_alt
                    })
                    .border_1()
                    .border_color(if !is_screen { pal.accent } else { pal.border })
                    .text_size(px(pal.metrics.get(Metric::Share)))
                    .text_color(if !is_screen {
                        pal.accent_text
                    } else {
                        pal.text
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_screen_share_mode(ScreenShareMode::Window);
                        cx.notify();
                    }))
                    .child(self.i18n.t(108).to_string()),
            );

        let res_dd_open = self.menus.sharing.visible() == Some(CallPopover::Resolution);
        let fps_dd_open = self.menus.sharing.visible() == Some(CallPopover::Fps);

        let mut res_col = div()
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(pal.metrics.get(Metric::ShareLabel)))
                    .text_color(pal.muted)
                    .child(self.i18n.t(109).to_string()),
            )
            .child(
                div()
                    .id("modal-badge-res")
                    .min_h(px(36.0))
                    .py(px(6.))
                    .flex_shrink_0()
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .bg(pal.surface_alt)
                    .border_1()
                    .border_color(if res_dd_open { pal.accent } else { pal.border })
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(pal.metrics.get(Metric::Share)))
                    .text_color(pal.text)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menus.sharing.toggle(CallPopover::Resolution);
                        this.menus.audio.close();
                        cx.notify();
                    }))
                    .child(self.screen_preset_short_label(self.screen_preset))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::ShareLabel)))
                            .text_color(pal.muted)
                            .child(if res_dd_open { "▴" } else { "▾" }),
                    ),
            );
        if res_dd_open {
            let mut list = div()
                .rounded(px(8.0))
                .border_1()
                .border_color(pal.border)
                .bg(pal.surface)
                .p(px(4.0))
                .flex()
                .flex_col()
                .gap(px(2.0));
            for preset in [
                ScreenQualityPreset::Low,
                ScreenQualityPreset::Medium,
                ScreenQualityPreset::High,
                ScreenQualityPreset::Original,
            ] {
                let active = self.screen_preset == preset;
                let label = self.screen_preset_short_label(preset);
                list = list.child(
                    div()
                        .id(SharedString::from(format!("modal-preset-{}", preset.id())))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(if active { pal.accent } else { pal.surface })
                        .hover(|s| s.bg(if active { pal.accent } else { pal.item_hover }))
                        .text_size(px(pal.metrics.get(Metric::Share)))
                        .text_color(if active { pal.accent_text } else { pal.text })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_screen_preset(preset);
                            this.menus.sharing.close();
                            cx.notify();
                        }))
                        .child(label),
                );
            }
            res_col = res_col.child(dropdown(&self.menus.sharing, list, 185.));
        }

        let mut fps_col = div()
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(pal.metrics.get(Metric::ShareLabel)))
                    .text_color(pal.muted)
                    .child(self.i18n.t(120).to_string()),
            )
            .child(
                div()
                    .id("modal-badge-fps")
                    .min_h(px(36.0))
                    .py(px(6.))
                    .flex_shrink_0()
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .bg(pal.surface_alt)
                    .border_1()
                    .border_color(if fps_dd_open { pal.accent } else { pal.border })
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(pal.metrics.get(Metric::Share)))
                    .text_color(pal.text)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menus.sharing.toggle(CallPopover::Fps);
                        this.menus.audio.close();
                        cx.notify();
                    }))
                    .child(format!("{}", self.screen_fps))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::ShareLabel)))
                            .text_color(pal.muted)
                            .child(if fps_dd_open { "▴" } else { "▾" }),
                    ),
            );
        if fps_dd_open {
            let mut list = div()
                .rounded(px(8.0))
                .border_1()
                .border_color(pal.border)
                .bg(pal.surface)
                .p(px(4.0))
                .flex()
                .flex_col()
                .gap(px(2.0));
            for fps in [30u32, 60, 120, 144] {
                let active = self.screen_fps == fps;
                list = list.child(
                    div()
                        .id(SharedString::from(format!("modal-fps-{fps}")))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(if active { pal.accent } else { pal.surface })
                        .hover(|s| s.bg(if active { pal.accent } else { pal.item_hover }))
                        .text_size(px(pal.metrics.get(Metric::Share)))
                        .text_color(if active { pal.accent_text } else { pal.text })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_screen_fps(fps);
                            this.menus.sharing.close();
                            cx.notify();
                        }))
                        .child(format!("{fps}")),
                );
            }
            fps_col = fps_col.child(dropdown(&self.menus.sharing, list, 140.));
        }

        let quality_fps_row = div()
            .flex()
            .items_start()
            .gap(px(10.0))
            .child(res_col)
            .child(fps_col);

        let audio_toggle =
            div()
                .id("screen-audio-toggle")
                .w(px(44.0))
                .h(px(24.0))
                .rounded(px(12.0))
                .bg(if self.screen_share_audio {
                    pal.accent
                } else {
                    pal.surface_alt
                })
                .border_1()
                .border_color(if self.screen_share_audio {
                    pal.accent
                } else {
                    pal.border
                })
                .p(px(2.0))
                .flex()
                .items_center()
                .justify_start()
                .when(self.screen_share_audio, |el| el.justify_end())
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.screen_share_audio = !this.screen_share_audio;
                    if !this.screen_share_audio {
                        this.menus.audio.close();
                    }
                    cx.notify();
                }))
                .child(div().w(px(18.0)).h(px(18.0)).rounded(px(9.0)).bg(
                    if self.screen_share_audio {
                        pal.accent_text
                    } else {
                        pal.muted
                    },
                ));

        let audio_row = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(pal.metrics.get(Metric::Share)))
                    .text_color(pal.text)
                    .child(self.i18n.t(110).to_string()),
            )
            .child(audio_toggle);

        let mut content = div().flex().flex_col().gap(px(14.0)).child(mode_row);

        // X11 source picker list (Wayland uses native XDG Desktop Portal picker on Start)
        if !is_wayland {
            let mut src_list = div()
                .id("screen-sources-list")
                .max_h(px(170.0))
                .overflow_y_scroll()
                .rounded(px(8.0))
                .border_1()
                .border_color(pal.border)
                .bg(pal.surface_alt)
                .p(px(6.0))
                .flex()
                .flex_col()
                .gap(px(4.0));

            for src in &self.screen_sources {
                let sid = src.id;
                let selected = self.selected_screen_source_id == Some(sid);
                src_list = src_list.child(
                    div()
                        .id(SharedString::from(format!("screen-src-{sid}")))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(6.0))
                        .bg(if selected { pal.accent } else { pal.surface })
                        .text_size(px(pal.metrics.get(Metric::Share)))
                        .text_color(if selected { pal.accent_text } else { pal.text })
                        .truncate()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_screen_source_id = Some(sid);
                            cx.notify();
                        }))
                        .child(src.title.clone()),
                );
            }

            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::ShareLabel)))
                            .text_color(pal.muted)
                            .child(self.i18n.t(116).to_string()),
                    )
                    .child(src_list),
            );
        }

        content = content.child(quality_fps_row).child(audio_row);

        // Per-window audio app selector when sharing a Window with Audio enabled
        if self.screen_share_audio && !is_screen {
            let current_audio_label = match &self.screen_audio_target {
                ScreenAudioTarget::Auto => self.i18n.t(112).to_string(),
                ScreenAudioTarget::System => self.i18n.t(113).to_string(),
                ScreenAudioTarget::App { app_name, .. } => app_name
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| self.i18n.t(112).to_string()),
            };

            let mut audio_box = div()
                .relative()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(pal.metrics.get(Metric::ShareLabel)))
                        .text_color(pal.muted)
                        .child(self.i18n.t(111).to_string()),
                )
                .child(
                    div()
                        .id("screen-audio-target-btn")
                        .h(px(36.0))
                        .px(px(12.0))
                        .rounded(px(8.0))
                        .bg(pal.surface_alt)
                        .border_1()
                        .border_color(if self.menus.audio.visible().is_some() {
                            pal.accent
                        } else {
                            pal.border
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(pal.metrics.get(Metric::Share)))
                        .text_color(pal.text)
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.menus.sharing.close();
                            this.menus.audio.toggle(());
                            cx.notify();
                        }))
                        .child(div().truncate().child(current_audio_label))
                        .child(
                            div()
                                .text_size(px(pal.metrics.get(Metric::ShareLabel)))
                                .text_color(pal.muted)
                                .child("▾"),
                        ),
                );

            if self.menus.audio.visible().is_some() {
                let mut list = div()
                    .id("screen-audio-target-list")
                    .max_h(px(150.0))
                    .overflow_y_scroll()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(pal.border)
                    .bg(pal.surface)
                    .p(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0));

                let auto_sel = self.screen_audio_target == ScreenAudioTarget::Auto;
                list = list.child(
                    div()
                        .id("screen-audio-opt-auto")
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(if auto_sel { pal.accent } else { pal.surface })
                        .hover(|s| s.bg(if auto_sel { pal.accent } else { pal.item_hover }))
                        .text_size(px(pal.metrics.get(Metric::Share)))
                        .text_color(if auto_sel { pal.accent_text } else { pal.text })
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.screen_audio_target = ScreenAudioTarget::Auto;
                            this.menus.audio.close();
                            cx.notify();
                        }))
                        .child(self.i18n.t(112).to_string()),
                );

                let sys_sel = self.screen_audio_target == ScreenAudioTarget::System;
                list = list.child(
                    div()
                        .id("screen-audio-opt-system")
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(if sys_sel { pal.accent } else { pal.surface })
                        .hover(|s| s.bg(if sys_sel { pal.accent } else { pal.item_hover }))
                        .text_size(px(pal.metrics.get(Metric::Share)))
                        .text_color(if sys_sel { pal.accent_text } else { pal.text })
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.screen_audio_target = ScreenAudioTarget::System;
                            this.menus.audio.close();
                            cx.notify();
                        }))
                        .child(self.i18n.t(113).to_string()),
                );

                for (idx, app) in self.audio_apps.iter().enumerate() {
                    let target = ScreenAudioTarget::App {
                        pid: if app.pid > 0 { Some(app.pid) } else { None },
                        serial: if app.serial.is_empty() {
                            None
                        } else {
                            Some(app.serial.clone())
                        },
                        app_name: Some(app.app_name.clone()),
                    };
                    let sel = self.screen_audio_target == target;
                    let label = app.app_name.clone();
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("screen-audio-opt-app-{idx}")))
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(6.0))
                            .bg(if sel { pal.accent } else { pal.surface })
                            .hover(|s| s.bg(if sel { pal.accent } else { pal.item_hover }))
                            .text_size(px(pal.metrics.get(Metric::Share)))
                            .text_color(if sel { pal.accent_text } else { pal.text })
                            .truncate()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.screen_audio_target = target.clone();
                                this.menus.audio.close();
                                cx.notify();
                            }))
                            .child(label),
                    );
                }

                audio_box = audio_box.child(dropdown(&self.menus.audio, list, 280.));
            }

            content = content.child(audio_box);
        }

        let can_start = self.can_start_screen_share();
        let start_btn = div()
            .id("btn-start-screen-share")
            .min_h(px(40.0))
            .py(px(6.))
            .flex_shrink_0()
            .rounded(px(10.0))
            .bg(pal.accent)
            .text_size(px(pal.metrics.get(Metric::Share)))
            .text_color(pal.accent_text)
            .flex()
            .items_center()
            .justify_center()
            .when(!can_start, |b| b.opacity(0.45))
            .when(can_start, |b| {
                b.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_start_screen_share();
                    cx.notify();
                }))
            })
            .child(self.i18n.t(114).to_string());

        content.child(start_btn)
    }

    fn render_modal_settings(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        match self.settings_tab {
            SettingsTab::Camera => self.render_camera(pal, cx),
            SettingsTab::Notifications => self
                .render_settings_notifications(pal, cx)
                .into_any_element(),
            SettingsTab::Sound => self.render_sound(pal, cx).into_any_element(),
            SettingsTab::Dev => self.render_dev(pal, cx).into_any_element(),
            SettingsTab::General => self.render_settings_general(pal, cx).into_any_element(),
            SettingsTab::Themes => self.render_settings_themes(pal, cx).into_any_element(),
            SettingsTab::About => self.render_settings_about(pal, cx).into_any_element(),
        }
    }

    fn render_settings_general(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let current_lang_label = match self.config.language {
            LanguagePref::Auto => self.i18n.t(48).to_string(),
            LanguagePref::En => "English".to_string(),
            LanguagePref::Ru => "Русский".to_string(),
        };
        let lang_open = self.menus.settings.visible() == Some(SettingsDropdown::Language);

        let mut lang_control = div()
            .w(px(148.))
            .relative()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .id("set-dropdown-lang")
                    .w_full()
                    .min_h(px(44.0))
                    .py(px(6.))
                    .flex_shrink_0()
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .bg(pal.surface_alt)
                    .border_1()
                    .border_color(if lang_open { pal.accent } else { pal.border })
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(pal.metrics.get(Metric::Dropdown)))
                    .text_color(pal.text)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menus.devices.close();
                        this.menus.settings.toggle(SettingsDropdown::Language);
                        cx.notify();
                    }))
                    .child(current_lang_label)
                    .child(chat_icon!("chevron-down", 16., pal.text)),
            );

        if lang_open {
            let mut menu = div()
                .rounded(px(8.0))
                .bg(pal.surface_alt)
                .border_1()
                .border_color(pal.divider)
                .p(px(4.0))
                .flex()
                .flex_col()
                .gap(px(2.0));
            for (pref, id, label) in [
                (LanguagePref::Auto, "set-lang-auto", self.i18n.t(48)),
                (LanguagePref::En, "set-lang-en", "English"),
                (LanguagePref::Ru, "set-lang-ru", "Русский"),
            ] {
                let active = self.config.language == pref;
                menu = menu.child(
                    div()
                        .id(id)
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(if active {
                            pal.item_active
                        } else {
                            pal.surface_alt
                        })
                        .when(!active, |row| row.hover(|s| s.bg(pal.item_hover)))
                        .text_size(px(pal.metrics.get(Metric::Dropdown)))
                        .text_color(if active { pal.accent_text } else { pal.text })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_language(pref);
                            this.menus.settings.close();
                            cx.notify();
                        }))
                        .child(label.to_string()),
                );
            }
            lang_control = lang_control.child(dropdown(&self.menus.settings, menu, 148.));
        }

        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(0.))
            .child(appearance::preference_row(
                Some(include_bytes!("../../../assets/icons/languages.svg")),
                self.i18n.t(46).into(),
                lang_control,
                pal,
            ))
            .child(appearance::preference_row(
                Some(include_bytes!("../../../assets/icons/images.svg")),
                self.i18n.t(134).into(),
                self.preference_toggle("external-images", self.config.external_images, pal, cx),
                pal,
            ))
            .child(appearance::preference_row(
                Some(include_bytes!(
                    "../../../assets/icons/picture-in-picture-2.svg"
                )),
                self.i18n.t(135).into(),
                self.preference_toggle("auto-pip", self.config.auto_pip, pal, cx),
                pal,
            ));
        if self.config.auto_pip {
            let mut corner = div().w(px(152.)).text_color(pal.text).relative().child(
                div()
                    .id("pip-corner")
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_h(px(44.))
                    .py(px(6.))
                    .flex_shrink_0()
                    .px(px(12.))
                    .rounded(px(8.))
                    .bg(pal.surface_alt)
                    .cursor_pointer()
                    .text_size(px(pal.metrics.get(Metric::Dropdown)))
                    .child(
                        self.i18n
                            .t(137 + u32::from(self.config.pip_corner))
                            .to_string(),
                    )
                    .child(chat_icon!("chevron-down", 16., pal.text))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menus.devices.close();
                        this.menus.settings.toggle(SettingsDropdown::Corner);
                        cx.notify();
                    })),
            );
            if self.menus.settings.visible() == Some(SettingsDropdown::Corner) {
                let mut menu = div()
                    .bg(pal.surface_alt)
                    .rounded(px(8.))
                    .p(px(4.))
                    .flex()
                    .flex_col();
                for i in 0..4u8 {
                    menu = menu.child(
                        div()
                            .id(("corner", i as usize))
                            .px(px(8.))
                            .py(px(6.))
                            .text_size(px(pal.metrics.get(Metric::Dropdown)))
                            .cursor_pointer()
                            .hover(|d| d.bg(pal.item_hover))
                            .child(self.i18n.t(137 + u32::from(i)).to_string())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.config.pip_corner = i;
                                this.menus.settings.close();
                                let _ = this.config.save();
                                cx.notify();
                            })),
                    );
                }
                corner = corner.child(dropdown(
                    &self.menus.settings,
                    menu.text_color(pal.text),
                    152.,
                ));
            }
            body = body
                .child(appearance::preference_row(
                    None,
                    self.i18n.t(136).into(),
                    corner,
                    pal,
                ))
                .child(appearance::preference_row(
                    None,
                    self.i18n.t(141).into(),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(self.number_box(Metric::PipWidth, pal, cx))
                        .child("×")
                        .child(self.number_box(Metric::PipHeight, pal, cx)),
                    pal,
                ));
        }
        body
    }

    fn preference_toggle(
        &self,
        id: &'static str,
        on: bool,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div().flex().justify_end().child(
            div()
                .id(id)
                .w(px(46.))
                .h(px(26.))
                .rounded_full()
                .p(px(3.))
                .flex()
                .items_center()
                .when(on, |d| d.justify_end())
                .cursor_pointer()
                .bg(if on {
                    pal.tint
                } else {
                    pal.chat_bg.blend(pal.muted.opacity(0.52))
                })
                .child(div().size(px(20.)).rounded_full().bg(if on {
                    on_fill(pal.tint)
                } else {
                    pal.surface
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menus.settings.close();
                    if id == "mirror" {
                        this.hardware.settings.mirror = !on;
                        this.adjust_camera(false);
                    } else if id == "auto-pip" {
                        this.config.auto_pip = !on;
                    } else if id == "material-you" {
                        this.toggle_material_you(!on);
                    } else if id == "notifications-enabled" {
                        this.config.notifications_enabled = !on;
                    } else if id == "message-sound-enabled" {
                        this.config.message_sound_enabled = !on;
                    } else {
                        this.config.external_images = !on;
                        this.previews.clear(&mut this.retired_images);
                    }
                    let _ = this.config.save();
                    cx.notify();
                })),
        )
    }

    fn number_box(&self, key: Metric, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, _, min, max, _) = key.spec();
        let value = self
            .numbers
            .get(&key)
            .map(String::as_str)
            .unwrap_or_default();
        let invalid = value
            .parse::<u16>()
            .map_or(true, |v| !(min..=max).contains(&v));
        div()
            .w(px(if matches!(key, Metric::PipWidth | Metric::PipHeight) {
                80.
            } else {
                96.
            }))
            .when(invalid, |d| d.border_1().border_color(pal.danger))
            .child(self.render_compact_input(
                id,
                &format!("{min}–{max}"),
                value,
                false,
                ActiveField::Number(key),
                pal,
                cx,
            ))
    }

    fn dev_control(&self, key: Metric, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap(px(6.))
            .child(self.number_box(key, pal, cx));
        let current = self.metrics.get(key) as u16;
        for up in [false, true] {
            let enabled = !self.dev_invalid && current != key.stepped(current, up);
            row = row.child(
                div()
                    .id((if up { "increase" } else { "decrease" }, key as usize))
                    .aria_label(self.i18n.t(if up { 288 } else { 287 }).to_owned())
                    .size(px(32.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(20.))
                    .bg(pal.surface_alt)
                    .text_color(pal.text)
                    .when(!enabled, |d| d.opacity(0.38))
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .hover(|b| b.bg(pal.item_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.press_metric(key, up);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                    })
                    .child(if up { "+" } else { "−" }),
            );
        }
        row
    }

    fn render_dev(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div().flex().flex_col().gap(px(10.)).child(
            div()
                .id("reset-dev")
                .text_size(px(pal.metrics.get(Metric::Action)))
                .cursor_pointer()
                .text_color(pal.danger)
                .child(self.i18n.t(142).to_string())
                .on_click(cx.listener(|this, _, _, cx| {
                    let empty = crate::metrics::Metrics::default();
                    if empty.save(&crate::metrics::Metrics::path()).is_ok() {
                        this.metrics = empty;
                        this.dev_invalid = false;
                        this.reset_numbers();
                    } else {
                        this.error_banner = Some(format!("[SEIKA-DESK-5003] {}", this.i18n.t(149)));
                    }
                    cx.notify();
                })),
        );
        let mut tools = div()
            .flex()
            .gap(px(18.))
            .text_size(px(pal.metrics.get(Metric::Action)));
        for (export, id, label) in [(true, "export-dev", 318), (false, "import-dev", 319)] {
            tools = tools.child(
                div()
                    .id(id)
                    .cursor_pointer()
                    .text_color(pal.tint)
                    .child(self.i18n.t(label).to_string())
                    .on_click(cx.listener(move |app, _, _, cx| {
                        use crate::metrics::Metrics;
                        let metrics = app.metrics;
                        app.background(async move {
                            let dialog = rfd::AsyncFileDialog::new().add_filter("JSON", &["json"]);
                            let file = if export {
                                dialog.set_file_name("Seika-Dev.json").save_file().await
                            } else {
                                dialog.pick_file().await
                            };
                            let result = if let Some(file) = file {
                                tokio::task::spawn_blocking(move || {
                                    let path = file.path();
                                    if export {
                                        if path == Metrics::path() || metrics.export(path).is_err()
                                        {
                                            return Err(());
                                        }
                                        Ok(None)
                                    } else {
                                        Metrics::import(path).map(Some).map_err(|_| ())
                                    }
                                })
                                .await
                                .unwrap_or(Err(()))
                            } else {
                                Ok(None)
                            };
                            move |app: &mut Self| match result {
                                Ok(None) => {}
                                Ok(Some(next)) if next.save(&Metrics::path()).is_ok() => {
                                    app.metrics = next;
                                    app.dev_invalid = false;
                                    app.reset_numbers();
                                }
                                _ => {
                                    let code = if export {
                                        "SEIKA-DESK-5012"
                                    } else {
                                        "SEIKA-DESK-5013"
                                    };
                                    app.error_banner = Some(format!("[{code}] {}", app.i18n.t(320)))
                                }
                            }
                        });
                        cx.notify();
                    })),
            );
        }
        body = body.child(tools);
        if self.dev_invalid {
            body = body.child(
                div()
                    .text_color(pal.danger)
                    .child(format!("[SEIKA-DESK-5004] {}", self.i18n.t(241))),
            );
        }
        for &key in Metric::ALL {
            if matches!(key, Metric::PipWidth | Metric::PipHeight) {
                continue;
            }
            if key == Metric::Menu {
                body = body.child(
                    div()
                        .py(px(8.))
                        .border_t_1()
                        .border_color(pal.divider)
                        .child(self.i18n.t(143).to_string()),
                );
            }
            body = body.child(
                div()
                    .rounded(px(8.))
                    .px(px(8.))
                    .py(px(4.))
                    .when(self.metrics.get(key) as u16 != key.spec().1, |row| {
                        row.bg(gpui::Rgba {
                            a: 0.22,
                            ..pal.accent
                        })
                    })
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .justify_between()
                    .text_size(px(pal.metrics.get(Metric::Setting)))
                    .gap(px(12.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(self.i18n.t(key.spec().4).to_string()),
                    )
                    .child(self.dev_control(key, pal, cx)),
            );
        }
        body
    }

    fn render_sound(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.device_picker(Kind::Input, 258, pal, cx))
            .child(self.device_picker(Kind::Output, 259, pal, cx));
        for (kind, label, id, value, max) in [
            (
                SliderKind::CueVolume,
                257,
                "slider-cue",
                self.config.cue_volume,
                100.,
            ),
            (
                SliderKind::MicVolume,
                84,
                "slider-mic",
                self.audio.mic_volume_percent,
                200.,
            ),
            (
                SliderKind::NoiseSuppression,
                56,
                "slider-noise",
                self.audio.noise_suppression_level,
                100.,
            ),
            (
                SliderKind::Clicks,
                119,
                "slider-clicks",
                self.audio.click_suppression,
                100.,
            ),
        ] {
            body = body.child(render_settings_row(
                self.i18n.t(label).into(),
                self.render_slider_control(
                    id,
                    kind,
                    format!("{value}%"),
                    f32::from(value) / max,
                    pal,
                    cx,
                ),
                pal,
            ));
        }
        let sound_count = seika_media::sound_cues::MESSAGE_SOUND_COUNT as u8;
        let cur_sound = self.config.message_sound.min(sound_count - 1);
        let sound_open = self.menus.settings.visible() == Some(SettingsDropdown::MessageSound);
        let mut sound_control = div().relative().w_full().child(
            div()
                .id("settings-msg-sound-btn")
                .w_full()
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(pal.surface_alt)
                .border_1()
                .border_color(if sound_open { pal.accent } else { pal.border })
                .text_size(px(pal.metrics.get(Metric::Dropdown)))
                .text_color(pal.text)
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menus.devices.close();
                    this.menus.settings.toggle(SettingsDropdown::MessageSound);
                    cx.notify();
                }))
                .child(self.i18n.t(380 + u32::from(cur_sound)).to_string())
                .child(
                    div()
                        .text_size(px(pal.metrics.get(Metric::Arrow)))
                        .text_color(pal.muted)
                        .child(if sound_open { "▴" } else { "▾" }),
                ),
        );
        if sound_open {
            let mut menu = div()
                .rounded(px(8.0))
                .bg(pal.surface_alt)
                .border_1()
                .border_color(pal.divider)
                .p(px(4.0))
                .flex()
                .flex_col()
                .gap(px(2.0));
            for idx in 0u8..sound_count {
                let active = cur_sound == idx;
                let text_color = if active { pal.accent_text } else { pal.text };
                let vol = self.config.message_sound_volume;
                menu = menu.child(
                    div()
                        .id(SharedString::from(format!("set-msg-sound-{idx}")))
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(if active {
                            pal.item_active
                        } else {
                            pal.surface_alt
                        })
                        .when(!active, |row| row.hover(|s| s.bg(pal.item_hover)))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_message_sound(idx);
                            this.menus.settings.close();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_size(px(pal.metrics.get(Metric::Dropdown)))
                                .text_color(text_color)
                                .child(self.i18n.t(380 + u32::from(idx)).to_string()),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("preview-msg-sound-{idx}")))
                                .w(px(26.0))
                                .h(px(24.0))
                                .rounded(px(5.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(pal.surface))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    seika_media::sound_cues::play_message_sound(idx, vol);
                                    cx.stop_propagation();
                                }))
                                .child(render_speaker_icon(false, text_color)),
                        ),
                );
            }
            sound_control = sound_control.child(dropdown(&self.menus.settings, menu, 226.));
        }
        let msg_vol = self.config.message_sound_volume;
        let delay = self.config.test_delay;
        body.child(div().h(px(1.)).bg(pal.border))
            .child(render_settings_row(
                self.i18n.t(377).to_string(),
                self.preference_toggle(
                    "message-sound-enabled",
                    self.config.message_sound_enabled,
                    pal,
                    cx,
                ),
                pal,
            ))
            .child(render_settings_row(
                self.i18n.t(378).to_string(),
                sound_control,
                pal,
            ))
            .child(render_settings_row(
                self.i18n.t(379).to_string(),
                self.render_slider_control(
                    "slider-msg-sound",
                    SliderKind::MessageSoundVolume,
                    format!("{msg_vol}%"),
                    f32::from(msg_vol) / 100.,
                    pal,
                    cx,
                ),
                pal,
            ))
            .child(div().h(px(1.)).bg(pal.border))
            .child(
                div()
                    .flex()
                    .gap(px(16.))
                    .items_center()
                    .child(
                        div()
                            .w_1_2()
                            .id("mic-test")
                            .cursor_pointer()
                            .flex()
                            .justify_center()
                            .rounded(px(8.))
                            .py(px(10.))
                            .bg(if self.mic_test.is_some() {
                                pal.danger
                            } else {
                                pal.accent
                            })
                            .text_color(pal.accent_text)
                            .text_size(px(pal.metrics.get(Metric::Action)))
                            .child(
                                self.i18n
                                    .t(if self.mic_test.is_some() { 263 } else { 262 })
                                    .to_string(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.mic_test.take().is_none() {
                                    let _enter = this.rt.enter();
                                    this.mic_test = Some(seika_media::rtc::MicTest::start(
                                        &this.audio,
                                        this.config.test_delay,
                                    ));
                                }
                                cx.notify();
                            })),
                    )
                    .child(div().w_1_2().child(self.render_slider_control(
                        "slider-delay",
                        SliderKind::Delay,
                        format!("{}  {delay} {}", self.i18n.t(132), self.i18n.t(133)),
                        f32::from(delay) / 3000.,
                        pal,
                        cx,
                    ))),
            )
    }

    fn render_settings_notifications(
        &self,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mode = self.config.notification_preview.min(2);
        let label_for = |m: u8| match m {
            0 => self.i18n.t(373),
            1 => self.i18n.t(374),
            _ => self.i18n.t(375),
        };
        let open = self.menus.settings.visible() == Some(SettingsDropdown::NotificationPreview);
        let mut preview_control = div().relative().child(
            div()
                .id("settings-notif-preview-btn")
                .w(px(226.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(pal.surface_alt)
                .border_1()
                .border_color(if open { pal.accent } else { pal.border })
                .text_size(px(pal.metrics.get(Metric::Dropdown)))
                .text_color(pal.text)
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menus.devices.close();
                    this.menus
                        .settings
                        .toggle(SettingsDropdown::NotificationPreview);
                    cx.notify();
                }))
                .child(label_for(mode).to_string())
                .child(
                    div()
                        .text_size(px(pal.metrics.get(Metric::Arrow)))
                        .text_color(pal.muted)
                        .child(if open { "▴" } else { "▾" }),
                ),
        );
        if open {
            let mut menu = div()
                .rounded(px(8.0))
                .bg(pal.surface_alt)
                .border_1()
                .border_color(pal.divider)
                .p(px(4.0))
                .flex()
                .flex_col()
                .gap(px(2.0));
            for opt in 0u8..=2 {
                let active = mode == opt;
                menu = menu.child(
                    div()
                        .id(SharedString::from(format!("set-notif-preview-{opt}")))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(if active {
                            pal.item_active
                        } else {
                            pal.surface_alt
                        })
                        .when(!active, |row| row.hover(|s| s.bg(pal.item_hover)))
                        .text_size(px(pal.metrics.get(Metric::Dropdown)))
                        .text_color(if active { pal.accent_text } else { pal.text })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_notification_preview(opt);
                            this.menus.settings.close();
                            cx.notify();
                        }))
                        .child(label_for(opt).to_string()),
                );
            }
            preview_control = preview_control.child(dropdown(&self.menus.settings, menu, 226.));
        }

        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(render_settings_row(
                self.i18n.t(343).to_string(),
                self.preference_toggle(
                    "notifications-enabled",
                    self.config.notifications_enabled,
                    pal,
                    cx,
                ),
                pal,
            ))
            .child(div().h(px(1.0)).bg(pal.border))
            .child(render_settings_row(
                self.i18n.t(372).to_string(),
                preview_control,
                pal,
            ))
    }

    fn render_settings_themes(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = div()
            .flex()
            .flex_col()
            .child(self.theme_choices(pal, cx))
            .child(self.preview_choices(pal, cx));
        if self.config.theme.is_rose() {
            return rows;
        }
        rows = rows.child(
            div()
                .min_h(px(58.))
                .flex()
                .items_center()
                .gap(px(12.))
                .border_t_1()
                .border_color(pal.divider)
                .child(chat_icon!("palette", 19., pal.tint))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(self.i18n.t(367).to_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(pal.muted)
                                .child(self.i18n.t(426).to_owned()),
                        ),
                )
                .child(self.preference_toggle("material-you", self.config.material_you, pal, cx)),
        );

        if self.config.material_you {
            if self.material.probed && !self.material.auto_detected {
                rows = rows
                    .child(div().h(px(1.0)).bg(pal.border))
                    .child(render_settings_row(
                        self.i18n.t(368).to_string(),
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .size(px(28.0))
                                    .rounded_full()
                                    .bg(pal.accent)
                                    .border_2()
                                    .border_color(pal.divider),
                            )
                            .child(
                                div()
                                    .id("material-upload-wallpaper")
                                    .px(px(16.0))
                                    .py(px(8.0))
                                    .rounded(px(8.0))
                                    .bg(pal.accent)
                                    .text_color(pal.accent_text)
                                    .text_size(px(pal.metrics.get(Metric::Action)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pick_material_wallpaper();
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(369).to_string()),
                            ),
                        pal,
                    ));
            }
        } else {
            let controls = [
                self.render_color_setting_control(
                    "color-swatch-accent",
                    "color-hex-accent",
                    ColorTarget::Accent,
                    pal.accent,
                    pal.accent_hex,
                    &self.accent_hex_input,
                    ActiveField::ColorAccentHex,
                    pal,
                    self.i18n.t(94),
                    cx,
                ),
                self.render_color_setting_control(
                    "color-swatch-bubble-out",
                    "color-hex-bubble-out",
                    ColorTarget::BubbleOut,
                    pal.bubble_out,
                    pal.bubble_out_hex,
                    &self.bubble_out_hex_input,
                    ActiveField::ColorBubbleOutHex,
                    pal,
                    self.i18n.t(95),
                    cx,
                ),
                self.render_color_setting_control(
                    "color-swatch-bubble-in",
                    "color-hex-bubble-in",
                    ColorTarget::BubbleIn,
                    pal.bubble_in,
                    pal.bubble_in_hex,
                    &self.bubble_in_hex_input,
                    ActiveField::ColorBubbleInHex,
                    pal,
                    self.i18n.t(96),
                    cx,
                ),
                self.render_color_setting_control(
                    "color-swatch-attachment",
                    "color-hex-attachment",
                    ColorTarget::Attachment,
                    pal.attachment_bg,
                    pal.attachment_hex,
                    &self.attachment_hex_input,
                    ActiveField::ColorAttachmentHex,
                    pal,
                    self.i18n.t(366),
                    cx,
                ),
            ];
            let mut grid = div().mt(px(16.)).flex().flex_wrap().w_full();
            for cell in controls {
                grid = grid.child(
                    div()
                        .when(self.settings_content_width() >= 610., |d| d.w_1_2())
                        .when(self.settings_content_width() < 610., |d| d.w_full())
                        .border_t_1()
                        .border_color(pal.border)
                        .py(px(9.))
                        .pr(px(16.))
                        .child(cell),
                );
            }
            rows = rows.child(grid).child(
                div().mt(px(12.)).flex().child(
                    div()
                        .id("reset-colors")
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .py(px(9.))
                        .px(px(6.))
                        .rounded(px(9.))
                        .text_color(pal.tint)
                        .hover(|d| d.bg(pal.soft))
                        .child(chat_icon!("rotate-ccw", 18., pal.tint))
                        .child(self.i18n.t(457).to_owned())
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.reset_colors();
                            cx.notify();
                        })),
                ),
            );
        }

        rows
    }

    #[allow(clippy::too_many_arguments)]
    fn render_color_setting_control(
        &self,
        swatch_id: &'static str,
        input_id: &'static str,
        target: ColorTarget,
        swatch_color: gpui::Rgba,
        current_hex: u32,
        hex_value: &str,
        field: ActiveField,
        pal: Palette,
        label: &str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .id(swatch_id)
                    .w(px(34.0))
                    .h(px(34.0))
                    .rounded(px(17.0))
                    .flex_shrink_0()
                    .bg(swatch_color)
                    .border_2()
                    .border_color(pal.divider)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_color_picker(target, current_hex);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(15.))
                    .child(label.to_owned()),
            )
            .child(
                div()
                    .w(px(76.))
                    .flex_shrink_0()
                    .child(self.render_borderless_input(
                        input_id,
                        "#000000",
                        hex_value,
                        field,
                        Palette {
                            text: pal.muted,
                            ..pal
                        },
                        cx,
                    )),
            )
    }

    fn render_settings_about(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut header = div().flex().items_center().gap(px(14.0));
        if let Some(icon) = &self.app_icon_image {
            header = header.child(
                div()
                    .id("about-logo")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.logo_last.elapsed() > std::time::Duration::from_millis(650) {
                            this.logo_clicks = 0;
                        }
                        this.logo_last = std::time::Instant::now();
                        this.logo_clicks += 1;
                        if this.logo_clicks == 5 {
                            this.logo_clicks = 0;
                            this.config.dev_visible = !this.config.dev_visible;
                            let _ = this.config.save();
                            cx.notify();
                        }
                    }))
                    .child(
                        img(icon.clone())
                            .w(px(48.0))
                            .h(px(48.0))
                            .object_fit(ObjectFit::Contain),
                    ),
            );
        }
        header = header.child(
            div()
                .text_size(px(pal.metrics.get(Metric::About)))
                .text_color(pal.text)
                .child(seika_core::APP_NAME.to_string()),
        );

        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(header)
            .child(div().h(px(1.0)).bg(pal.border))
            .child(render_settings_row(
                self.i18n.t(458).to_string(),
                div()
                    .text_size(px(pal.metrics.get(Metric::License)))
                    .text_color(pal.text)
                    .child(
                        env!("CARGO_PKG_VERSION")
                            .strip_prefix("0.0.0-dev.")
                            .map_or_else(
                                || env!("CARGO_PKG_VERSION").to_string(),
                                |n| format!("dev.{n}"),
                            ),
                    ),
                pal,
            ))
            .child(div().h(px(1.0)).bg(pal.border))
            .child(render_settings_row(
                self.i18n.t(97).to_string(),
                div()
                    .text_size(px(pal.metrics.get(Metric::License)))
                    .text_color(pal.text)
                    .child("GPL-3.0"),
                pal,
            ))
            .child(div().h(px(1.0)).bg(pal.border))
            .child(render_settings_row(
                self.i18n.t(98).to_string(),
                div()
                    .id("about-repo-link")
                    .text_size(px(pal.metrics.get(Metric::License)))
                    .text_color(pal.tint)
                    .underline()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, _| {
                        this.open_external_url("https://github.com/yrmuq/seika-desktop");
                    }))
                    .child("GitHub"),
                pal,
            ))
    }

    fn render_color_picker_overlay(
        &self,
        target: ColorTarget,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let title = match target {
            ColorTarget::Accent => self.i18n.t(94).to_string(),
            ColorTarget::BubbleOut => self.i18n.t(95).to_string(),
            ColorTarget::BubbleIn => self.i18n.t(96).to_string(),
            ColorTarget::Attachment => self.i18n.t(366).to_string(),
        };
        let cur_hex = hsv_to_rgb_u32(
            self.color_picker_h,
            self.color_picker_s,
            self.color_picker_v,
        );
        let preview_color = rgb(cur_hex);
        let sv_bounds_ref = self.color_picker_sv_bounds.clone();
        let hue_bounds_ref = self.color_picker_hue_bounds.clone();
        let cur_s = self.color_picker_s;
        let cur_v = self.color_picker_v;
        let cur_h = self.color_picker_h;

        let mut sv_box = div()
            .id("color-picker-sv")
            .relative()
            .w(px(268.0))
            .h(px(180.0))
            .rounded(px(8.0))
            .overflow_hidden()
            .border_1()
            .border_color(pal.divider)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.handle_color_sv_down(ev, cx);
                }),
            );

        if let Some(sv_img) = &self.color_picker_sv_image {
            sv_box = sv_box.child(img(sv_img.clone()).size_full().object_fit(ObjectFit::Fill));
        }

        sv_box = sv_box.child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    *sv_bounds_ref.borrow_mut() = Some(bounds);
                    let ox: f32 = bounds.origin.x.into();
                    let oy: f32 = bounds.origin.y.into();
                    let w: f32 = bounds.size.width.into();
                    let h: f32 = bounds.size.height.into();
                    let cx_pos = ox + cur_s.clamp(0.0, 1.0) * w;
                    let cy_pos = oy + (1.0 - cur_v.clamp(0.0, 1.0)) * h;
                    let r = 7.0f32;
                    window.paint_quad(quad(
                        Bounds::new(
                            point(px(cx_pos - r), px(cy_pos - r)),
                            size(px(r * 2.0), px(r * 2.0)),
                        ),
                        px(r),
                        Hsla::transparent_black(),
                        Edges::all(px(2.0)),
                        rgb(0xffffff),
                        BorderStyle::Solid,
                    ));
                    let r_in = 5.0f32;
                    window.paint_quad(quad(
                        Bounds::new(
                            point(px(cx_pos - r_in), px(cy_pos - r_in)),
                            size(px(r_in * 2.0), px(r_in * 2.0)),
                        ),
                        px(r_in),
                        Hsla::transparent_black(),
                        Edges::all(px(1.2)),
                        rgb(0x111111),
                        BorderStyle::Solid,
                    ));
                },
            )
            .absolute()
            .inset_0(),
        );

        let mut hue_box = div()
            .id("color-picker-hue")
            .relative()
            .w(px(268.0))
            .h(px(18.0))
            .rounded(px(9.0))
            .overflow_hidden()
            .border_1()
            .border_color(pal.divider)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.handle_color_hue_down(ev, cx);
                }),
            );

        if let Some(hue_img) = &self.color_picker_hue_image {
            hue_box = hue_box.child(img(hue_img.clone()).size_full().object_fit(ObjectFit::Fill));
        }

        hue_box = hue_box.child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    *hue_bounds_ref.borrow_mut() = Some(bounds);
                    let ox: f32 = bounds.origin.x.into();
                    let oy: f32 = bounds.origin.y.into();
                    let w: f32 = bounds.size.width.into();
                    let h: f32 = bounds.size.height.into();
                    let cx_pos = ox + (cur_h / 360.0).clamp(0.0, 1.0) * w;
                    let cy_pos = oy + h * 0.5;
                    let r = 7.5f32;
                    window.paint_quad(quad(
                        Bounds::new(
                            point(px(cx_pos - r), px(cy_pos - r)),
                            size(px(r * 2.0), px(r * 2.0)),
                        ),
                        px(r),
                        rgb(hsv_to_rgb_u32(cur_h, 1.0, 1.0)),
                        Edges::all(px(2.0)),
                        rgb(0xffffff),
                        BorderStyle::Solid,
                    ));
                },
            )
            .absolute()
            .inset_0(),
        );

        let (scale, reveal) = self.prefs.color_motion.frame();
        let card = div()
            .id("color-picker-card")
            .opacity(reveal)
            .relative()
            .occlude()
            .w(px(304. * scale))
            .overflow_hidden()
            .p(px(18. * scale))
            .rounded(px(14.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.divider)
            .flex()
            .flex_col()
            .gap(px(14.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div().pr(px(28.0)).flex().items_center().child(
                    div()
                        .text_size(px(pal.metrics.get(Metric::Confirmation)))
                        .text_color(pal.text)
                        .child(title),
                ),
            )
            .child(
                div()
                    .absolute()
                    .top(px(5.0))
                    .right(px(5.0))
                    .child(render_close_cross_btn(
                        "btn-color-picker-close",
                        pal,
                        cx.listener(|this, _, _, cx| {
                            this.close_color_picker();
                            cx.notify();
                        }),
                    )),
            )
            .child(sv_box)
            .child(hue_box)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w(px(36.0))
                            .h(px(36.0))
                            .rounded(px(18.0))
                            .flex_shrink_0()
                            .bg(preview_color)
                            .border_2()
                            .border_color(pal.divider),
                    )
                    .child(div().flex_1().min_w_0().child(self.render_compact_input(
                        "color-picker-hex-input",
                        "#000000",
                        &self.color_picker_hex_input,
                        false,
                        ActiveField::ColorPickerHex,
                        pal,
                        cx,
                    )))
                    .child(
                        div()
                            .id("btn-color-picker-ok")
                            .px(px(14.0))
                            .min_h(px(42.0))
                            .py(px(6.))
                            .flex_shrink_0()
                            .rounded(px(8.0))
                            .bg(pal.accent)
                            .text_color(pal.accent_text)
                            .text_size(px(pal.metrics.get(Metric::Action)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_color_picker();
                                cx.notify();
                            }))
                            .child("OK"),
                    ),
            );

        div()
            .id("color-picker-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .rounded_b(px(pal.window_radius))
            .bg(pal.modal_backdrop.opacity(reveal))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_color_picker();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(card)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_slider_control(
        &self,
        id: &'static str,
        kind: SliderKind,
        value_label: String,
        ratio: f32,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div().flex().justify_end().child(
                    div()
                        .text_size(px(pal.metrics.get(Metric::Slider)))
                        .text_color(pal.text)
                        .child(value_label),
                ),
            )
            .child(self.horizontal_rail(id, kind, ratio, pal, cx))
    }

    pub(crate) fn horizontal_rail(
        &self,
        id: &'static str,
        kind: SliderKind,
        ratio: f32,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ratio = ratio.clamp(0.0, 1.0);
        let slider_bounds = self.slider_bounds.clone();
        let track_color = pal.border;
        let fill_color = pal.accent;
        let surface_color = pal.surface;
        div()
            .id(id)
            .w_full()
            .h(px(28.0))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.handle_slider_mouse_down(kind, ev, cx);
                }),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let thumb_r = 8.0f32;
                        let left: f32 = bounds.origin.x.into();
                        let top: f32 = bounds.origin.y.into();
                        let full_w: f32 = bounds.size.width.into();
                        let full_h: f32 = bounds.size.height.into();
                        let track_left = left + thumb_r;
                        let track_w = (full_w - thumb_r * 2.0).max(1.0);
                        let center_y = top + full_h * 0.5;

                        slider_bounds.borrow_mut().insert(
                            kind,
                            Bounds::new(
                                point(px(track_left), bounds.origin.y),
                                size(px(track_w), bounds.size.height),
                            ),
                        );

                        // Background rail
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(px(track_left), px(center_y - 2.0)),
                                    size(px(track_w), px(4.0)),
                                ),
                                track_color,
                            )
                            .corner_radii(px(2.0)),
                        );

                        // Active fill
                        let fill_w = (track_w * ratio).max(0.0);
                        if fill_w > 0.5 {
                            window.paint_quad(
                                fill(
                                    Bounds::new(
                                        point(px(track_left), px(center_y - 2.0)),
                                        size(px(fill_w), px(4.0)),
                                    ),
                                    fill_color,
                                )
                                .corner_radii(px(2.0)),
                            );
                        }

                        // Draggable circular thumb
                        let thumb_cx = track_left + track_w * ratio;
                        window.paint_quad(quad(
                            Bounds::new(
                                point(px(thumb_cx - thumb_r), px(center_y - thumb_r)),
                                size(px(thumb_r * 2.0), px(thumb_r * 2.0)),
                            ),
                            px(thumb_r),
                            fill_color,
                            Edges::all(px(2.0)),
                            surface_color,
                            BorderStyle::Solid,
                        ));
                    },
                )
                .size_full(),
            )
    }
}

fn dropdown<T: Copy + PartialEq>(
    motion: &crate::app::motion::Menu<T>,
    menu: impl IntoElement,
    width: f32,
) -> impl IntoElement {
    div().absolute().left_0().top_full().child(
        gpui::deferred(
            gpui::anchored()
                .offset(point(px(0.), px(4.) - motion.shift()))
                .child(
                    div()
                        .id("overlay-list")
                        .map(|list| motion.paint(list))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .occlude()
                        .w(px(width))
                        .max_h(px(210.))
                        .overflow_y_scroll()
                        .child(menu),
                ),
        )
        .with_priority(2),
    )
}

fn render_settings_row(label: String, control: impl IntoElement, pal: Palette) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(16.0))
        .child(
            div()
                .w_1_2()
                .text_size(px(pal.metrics.get(Metric::Setting)))
                .text_color(pal.text)
                .child(label),
        )
        .child(div().w_1_2().min_w_0().child(control))
}

fn profile_chevron(color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let mut line = PathBuilder::stroke(px(1.6));
            line.move_to(bounds.origin + point(px(3.), px(5.)));
            line.line_to(bounds.origin + point(px(7.), px(9.)));
            line.line_to(bounds.origin + point(px(11.), px(5.)));
            if let Ok(path) = line.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(14.))
    .flex_shrink_0()
}

fn render_clip_icon(color: gpui::Rgba, side: f32) -> impl IntoElement {
    chat_icon!("paperclip", side, color)
}

fn render_smile_icon(color: gpui::Rgba) -> impl IntoElement {
    chat_icon!("smile", 23., color)
}

fn render_search_icon(color: gpui::Rgba) -> impl IntoElement {
    chat_icon!("search", 20., color)
}

fn render_gear_icon(color: gpui::Rgba) -> impl IntoElement {
    chat_icon!("settings", 18., color)
}

fn render_close_cross_btn(
    id: &'static str,
    pal: Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let color = pal.danger;
    div()
        .id(id)
        .w(px(28.0))
        .h(px(28.0))
        .rounded(px(6.0))
        .hover(|s| s.bg(pal.surface_alt))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_click(on_click)
        .child(render_cross_canvas(color))
}

fn render_cross_canvas(color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            let pad = 2.5f32;
            let mut p1 = PathBuilder::stroke(px(2.0));
            p1.move_to(point(px(x + pad), px(y + pad)));
            p1.line_to(point(px(x + w - pad), px(y + h - pad)));
            if let Ok(path) = p1.build() {
                window.paint_path(path, color);
            }
            let mut p2 = PathBuilder::stroke(px(2.0));
            p2.move_to(point(px(x + w - pad), px(y + pad)));
            p2.line_to(point(px(x + pad), px(y + h - pad)));
            if let Ok(path) = p2.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w(px(14.0))
    .h(px(14.0))
}

fn render_avatar_plus_overlay() -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let cx: f32 = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
                    let cy: f32 = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
                    let half = 11.0f32;
                    // Subtle dark shadow outline for contrast on any avatar without adding a background box
                    let shadow = gpui::rgba(0x000000aa);
                    let mut sh1 = PathBuilder::stroke(px(5.0));
                    sh1.move_to(point(px(cx - half), px(cy)));
                    sh1.line_to(point(px(cx + half), px(cy)));
                    if let Ok(path) = sh1.build() {
                        window.paint_path(path, shadow);
                    }
                    let mut sh2 = PathBuilder::stroke(px(5.0));
                    sh2.move_to(point(px(cx), px(cy - half)));
                    sh2.line_to(point(px(cx), px(cy + half)));
                    if let Ok(path) = sh2.build() {
                        window.paint_path(path, shadow);
                    }
                    let mut l1 = PathBuilder::stroke(px(2.8));
                    l1.move_to(point(px(cx - half), px(cy)));
                    l1.line_to(point(px(cx + half), px(cy)));
                    if let Ok(path) = l1.build() {
                        window.paint_path(path, rgb(0xffffff));
                    }
                    let mut l2 = PathBuilder::stroke(px(2.8));
                    l2.move_to(point(px(cx), px(cy - half)));
                    l2.line_to(point(px(cx), px(cy + half)));
                    if let Ok(path) = l2.build() {
                        window.paint_path(path, rgb(0xffffff));
                    }
                },
            )
            .w(px(30.0))
            .h(px(30.0)),
        )
}

fn render_pencil_icon(color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            // Pencil body diagonal
            let mut body = PathBuilder::stroke(px(1.7));
            body.move_to(point(px(x + 3.0), px(y + 12.5)));
            body.line_to(point(px(x + 11.2), px(y + 4.3)));
            body.line_to(point(px(x + 13.7), px(y + 6.8)));
            body.line_to(point(px(x + 5.5), px(y + 15.0)));
            body.line_to(point(px(x + 2.0), px(y + 15.5)));
            body.line_to(point(px(x + 3.0), px(y + 12.5)));
            if let Ok(path) = body.build() {
                window.paint_path(path, color);
            }
            // Eraser collar line
            let mut cap = PathBuilder::stroke(px(1.5));
            cap.move_to(point(px(x + 9.7), px(y + 5.8)));
            cap.line_to(point(px(x + 12.2), px(y + 8.3)));
            if let Ok(path) = cap.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w(px(16.0))
    .h(px(16.0))
}

fn render_check_circle_icon(bg: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            let r = w.min(h) * 0.5;
            window.paint_quad(
                fill(Bounds::new(point(px(x), px(y)), size(px(w), px(h))), bg).corner_radii(px(r)),
            );
            let mut check = PathBuilder::stroke(px(2.1));
            check.move_to(point(px(x + w * 0.27), px(y + h * 0.52)));
            check.line_to(point(px(x + w * 0.44), px(y + h * 0.68)));
            check.line_to(point(px(x + w * 0.74), px(y + h * 0.34)));
            if let Ok(path) = check.build() {
                window.paint_path(path, rgb(0xffffff));
            }
        },
    )
    .w(px(24.0))
    .h(px(24.0))
}

fn render_orange_info_icon() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            let r = w.min(h) * 0.5;
            window.paint_quad(
                fill(
                    Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
                    rgb(0xf59e0b),
                )
                .corner_radii(px(r)),
            );
            let dark = rgb(0x18181b);
            let cx = x + w * 0.5;
            // Dot of 'i'
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(px(cx - 1.3), px(y + h * 0.24)),
                        size(px(2.6), px(2.6)),
                    ),
                    dark,
                )
                .corner_radii(px(1.3)),
            );
            // Stem of 'i'
            let mut stem = PathBuilder::stroke(px(2.2));
            stem.move_to(point(px(cx), px(y + h * 0.44)));
            stem.line_to(point(px(cx), px(y + h * 0.76)));
            if let Ok(path) = stem.build() {
                window.paint_path(path, dark);
            }
        },
    )
    .w(px(24.0))
    .h(px(24.0))
}

fn render_send_icon(color: gpui::Rgba) -> impl IntoElement {
    chat_icon!("send-horizontal", 23., color)
}

fn audio_indicators(mic: bool, output: bool) -> impl IntoElement {
    let red = rgb(0xff515b);
    div()
        .flex()
        .flex_shrink_0()
        .gap(px(4.))
        .items_center()
        .justify_center()
        .when(mic, |d| d.child(render_mic_icon(true, red)))
        .when(output, |d| d.child(render_speaker_icon(true, red)))
}

pub(crate) fn render_mic_icon(muted: bool, color: gpui::Rgba) -> impl IntoElement {
    scaled_mic_icon(1., muted, color)
}

fn scaled_mic_icon(scale: f32, muted: bool, color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            let cx = x + w * 0.5;

            // Capsule body
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(px(cx - 3.2 * scale), px(y + 2.0 * scale)),
                        size(px(6.4 * scale), px(9.5 * scale)),
                    ),
                    color,
                )
                .corner_radii(px(3.2 * scale)),
            );

            // U-cradle arc around bottom of capsule
            let mut cradle = PathBuilder::stroke(px(1.7 * scale));
            let r = 5.4f32 * scale;
            let cy = y + 9.2 * scale;
            let steps = 12usize;
            for i in 0..=steps {
                let rad = (std::f32::consts::PI * (i as f32)) / (steps as f32);
                let pt = point(px(cx - r * rad.cos()), px(cy + r * rad.sin()));
                if i == 0 {
                    cradle.move_to(pt);
                } else {
                    cradle.line_to(pt);
                }
            }
            if let Ok(path) = cradle.build() {
                window.paint_path(path, color);
            }

            // Stand stem + base
            let mut stand = PathBuilder::stroke(px(1.7 * scale));
            stand.move_to(point(px(cx), px(cy + r)));
            stand.line_to(point(px(cx), px(y + h - 2.2 * scale)));
            if let Ok(path) = stand.build() {
                window.paint_path(path, color);
            }
            let mut base = PathBuilder::stroke(px(1.7 * scale));
            base.move_to(point(px(cx - 3.8 * scale), px(y + h - 2.2 * scale)));
            base.line_to(point(px(cx + 3.8 * scale), px(y + h - 2.2 * scale)));
            if let Ok(path) = base.build() {
                window.paint_path(path, color);
            }

            // Diagonal slash (top-left -> bottom-right) when muted
            if muted {
                let mut slash = PathBuilder::stroke(px(2.1 * scale));
                slash.move_to(point(px(x + 2.0 * scale), px(y + 2.0 * scale)));
                slash.line_to(point(px(x + w - 2.0 * scale), px(y + h - 2.0 * scale)));
                if let Ok(path) = slash.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .size(px(20. * scale))
}

fn render_webcam_icon(scale: f32, color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let h: f32 = bounds.size.height.into();
            let cy = y + h * 0.5;

            // Camera body rectangle
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(px(x + 1.5 * scale), px(cy - 5.2 * scale)),
                        size(px(11.5 * scale), px(10.4 * scale)),
                    ),
                    color,
                )
                .corner_radii(px(2.4 * scale)),
            );

            // Trapezoid lens cone on the right
            let mut lens = PathBuilder::fill();
            lens.move_to(point(px(x + 13.4 * scale), px(cy - 2.2 * scale)));
            lens.line_to(point(px(x + 18.5 * scale), px(cy - 4.8 * scale)));
            lens.line_to(point(px(x + 18.5 * scale), px(cy + 4.8 * scale)));
            lens.line_to(point(px(x + 13.4 * scale), px(cy + 2.2 * scale)));
            lens.close();
            if let Ok(path) = lens.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(20. * scale))
}

fn render_screen_icon(scale: f32, color: gpui::Rgba) -> impl IntoElement {
    scaled_monitor_icon(scale, color, None)
}

pub(crate) fn render_monitor_icon(color: gpui::Rgba, speaker: Option<bool>) -> impl IntoElement {
    scaled_monitor_icon(1., color, speaker)
}

fn scaled_monitor_icon(scale: f32, color: gpui::Rgba, speaker: Option<bool>) -> impl IntoElement {
    let side = scale * if speaker.is_some() { 24. } else { 20. };
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            let cx = x + w * 0.5;

            // Monitor frame
            window.paint_quad(quad(
                Bounds::new(
                    point(px(x + 1.5 * scale), px(y + 2.5 * scale)),
                    size(px(w - 3.0 * scale), px(h - 8.5 * scale)),
                ),
                px(2.4 * scale),
                Hsla::transparent_black(),
                Edges::all(px(1.8 * scale)),
                color,
                BorderStyle::Solid,
            ));

            if let Some(muted) = speaker {
                paint_speaker(
                    window,
                    cx - 6.5 * scale,
                    y + h * 0.5 - 1.75 * scale,
                    0.65 * scale,
                    muted,
                    color,
                );
            }

            // Stand stem
            let mut stem = PathBuilder::stroke(px(1.8 * scale));
            stem.move_to(point(px(cx), px(y + h - 6.0 * scale)));
            stem.line_to(point(px(cx), px(y + h - 2.5 * scale)));
            if let Ok(path) = stem.build() {
                window.paint_path(path, color);
            }

            // Stand base
            let mut base = PathBuilder::stroke(px(1.8 * scale));
            base.move_to(point(px(cx - 4.5 * scale), px(y + h - 2.5 * scale)));
            base.line_to(point(px(cx + 4.5 * scale), px(y + h - 2.5 * scale)));
            if let Ok(path) = base.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(side))
}

pub(crate) fn render_stop_ring(color: gpui::Rgba, progress: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let p = |x, y| {
                b.origin
                    + point(
                        b.size.width * ((x + 4.) / 48.),
                        b.size.height * ((y + 4.) / 48.),
                    )
            };
            let mut stroke = PathBuilder::stroke(px(2.1));
            stroke.move_to(p(12., 12.));
            stroke.line_to(p(28., 28.));
            if progress > 0. {
                stroke.move_to(p(20., -2.5));
                for i in 1..=96 {
                    let angle = std::f32::consts::TAU * progress.min(1.) * i as f32 / 96.;
                    stroke.line_to(p(20. + 22.5 * angle.sin(), 20. - 22.5 * angle.cos()));
                }
            }
            if let Ok(path) = stroke.build() {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

fn render_hangup(scale: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let p = |x: f32, y: f32| b.origin + point(px(x * scale), px(y * scale));
            let mut path = PathBuilder::fill();
            path.move_to(p(1., 12.));
            path.curve_to(p(23., 12.), p(12., 1.));
            path.line_to(p(23., 16.));
            path.curve_to(p(22., 17.), p(23., 17.));
            path.line_to(p(17., 17.));
            path.line_to(p(16., 16.));
            path.line_to(p(16., 12.));
            path.curve_to(p(8., 12.), p(12., 10.));
            path.line_to(p(8., 16.));
            path.line_to(p(7., 17.));
            path.line_to(p(2., 17.));
            path.curve_to(p(1., 16.), p(1., 17.));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(0xffffff));
            }
        },
    )
    .size(px(24. * scale))
}

fn render_handset(color: gpui::Rgba, side: f32) -> impl IntoElement {
    chat_icon!("phone", side, color)
}

fn render_file_icon(download: bool, color: gpui::Rgba) -> impl IntoElement {
    let side = if download { 20.0 } else { 28.0 };
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let p = |x: f32, y: f32| {
                point(
                    bounds.origin.x + px(x * side / 24.),
                    bounds.origin.y + px(y * side / 24.),
                )
            };
            let mut path = PathBuilder::stroke(px(1.7));
            if download {
                path.move_to(p(12., 2.));
                path.line_to(p(12., 16.));
                path.move_to(p(5., 10.));
                path.line_to(p(12., 17.));
                path.line_to(p(19., 10.));
                path.move_to(p(3., 21.));
                path.line_to(p(21., 21.));
            } else {
                path.move_to(p(5., 2.));
                path.line_to(p(14., 2.));
                path.line_to(p(20., 8.));
                path.line_to(p(20., 22.));
                path.line_to(p(5., 22.));
                path.close();
                path.move_to(p(14., 2.));
                path.line_to(p(14., 8.));
                path.line_to(p(20., 8.));
                path.move_to(p(8., 13.));
                path.line_to(p(17., 13.));
                path.move_to(p(8., 17.));
                path.line_to(p(15., 17.));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(side))
}

fn render_link_arrow_icon(color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let mut shaft = PathBuilder::stroke(px(1.8));
            shaft.move_to(point(px(x + 2.0), px(y + 8.0)));
            shaft.line_to(point(px(x + 8.0), px(y + 2.0)));
            if let Ok(path) = shaft.build() {
                window.paint_path(path, color);
            }
            let mut head = PathBuilder::stroke(px(1.8));
            head.move_to(point(px(x + 3.2), px(y + 2.0)));
            head.line_to(point(px(x + 8.0), px(y + 2.0)));
            head.line_to(point(px(x + 8.0), px(y + 6.8)));
            if let Ok(path) = head.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(10.0))
}

pub(crate) fn render_speaker_icon(muted: bool, color: gpui::Rgba) -> impl IntoElement {
    scaled_speaker_icon(1., muted, color)
}

fn scaled_speaker_icon(scale: f32, muted: bool, color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let h: f32 = bounds.size.height.into();
            let cy = y + h * 0.5;

            paint_speaker(window, x, cy, scale, muted, color);
        },
    )
    .size(px(20. * scale))
}

fn paint_speaker(
    window: &mut gpui::Window,
    x: f32,
    cy: f32,
    scale: f32,
    muted: bool,
    color: gpui::Rgba,
) {
    // Speaker body + flared cone
    let mut body = PathBuilder::fill();
    body.move_to(point(px(x + scale * 2.0), px(cy - scale * 3.0)));
    body.line_to(point(px(x + scale * 6.0), px(cy - scale * 3.0)));
    body.line_to(point(px(x + scale * 10.6), px(cy - scale * 6.6)));
    body.line_to(point(px(x + scale * 10.6), px(cy + scale * 6.6)));
    body.line_to(point(px(x + scale * 6.0), px(cy + scale * 3.0)));
    body.line_to(point(px(x + scale * 2.0), px(cy + scale * 3.0)));
    body.close();
    if let Ok(path) = body.build() {
        window.paint_path(path, color);
    }

    if muted {
        let mut slash = PathBuilder::stroke(px(scale * 2.));
        slash.move_to(point(px(x + scale * 1.5), px(cy - scale * 8.)));
        slash.line_to(point(px(x + scale * 18.), px(cy + scale * 8.)));
        if let Ok(path) = slash.build() {
            window.paint_path(path, color);
        }
    } else {
        // Two crisp acoustic wave arcs
        for r in [3.2f32, 6.0f32] {
            let mut wave = PathBuilder::stroke(px(scale * 1.6));
            let steps = 8usize;
            for i in 0..=steps {
                let deg = -48.0 + 96.0 * (i as f32) / (steps as f32);
                let rad = deg.to_radians();
                let pt = point(
                    px(x + scale * 11.2 + scale * r * rad.cos()),
                    px(cy + scale * r * rad.sin()),
                );
                if i == 0 {
                    wave.move_to(pt);
                } else {
                    wave.line_to(pt);
                }
            }
            if let Ok(path) = wave.build() {
                window.paint_path(path, color);
            }
        }
    }
}

fn render_pip_icon(color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();

            // Outer frame
            window.paint_quad(quad(
                Bounds::new(
                    point(px(x + 1.0), px(y + 2.0)),
                    size(px(w - 2.0), px(h - 4.0)),
                ),
                px(2.2),
                Hsla::transparent_black(),
                Edges::all(px(1.6)),
                color,
                BorderStyle::Solid,
            ));

            // Inset PiP sub-window in bottom-right
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(px(x + w - 8.5), px(y + h - 7.5)),
                        size(px(5.8), px(4.2)),
                    ),
                    color,
                )
                .corner_radii(px(1.0)),
            );
        },
    )
    .w(px(16.0))
    .h(px(16.0))
}

fn render_expand_icon(expanded: bool, color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();

            if !expanded {
                // Outward corners (expand)
                let corners = [
                    (x + 2.0, y + 6.0, x + 2.0, y + 2.0, x + 6.0, y + 2.0),
                    (
                        x + w - 6.0,
                        y + 2.0,
                        x + w - 2.0,
                        y + 2.0,
                        x + w - 2.0,
                        y + 6.0,
                    ),
                    (
                        x + 2.0,
                        y + h - 6.0,
                        x + 2.0,
                        y + h - 2.0,
                        x + 6.0,
                        y + h - 2.0,
                    ),
                    (
                        x + w - 6.0,
                        y + h - 2.0,
                        x + w - 2.0,
                        y + h - 2.0,
                        x + w - 2.0,
                        y + h - 6.0,
                    ),
                ];
                for (x0, y0, x1, y1, x2, y2) in corners {
                    let mut p = PathBuilder::stroke(px(1.7));
                    p.move_to(point(px(x0), px(y0)));
                    p.line_to(point(px(x1), px(y1)));
                    p.line_to(point(px(x2), px(y2)));
                    if let Ok(path) = p.build() {
                        window.paint_path(path, color);
                    }
                }
            } else {
                // Inward corners (collapse)
                let corners = [
                    (x + 6.0, y + 2.0, x + 6.0, y + 6.0, x + 2.0, y + 6.0),
                    (
                        x + w - 6.0,
                        y + 2.0,
                        x + w - 6.0,
                        y + 6.0,
                        x + w - 2.0,
                        y + 6.0,
                    ),
                    (
                        x + 2.0,
                        y + h - 6.0,
                        x + 6.0,
                        y + h - 6.0,
                        x + 6.0,
                        y + h - 2.0,
                    ),
                    (
                        x + w - 2.0,
                        y + h - 6.0,
                        x + w - 6.0,
                        y + h - 6.0,
                        x + w - 6.0,
                        y + h - 2.0,
                    ),
                ];
                for (x0, y0, x1, y1, x2, y2) in corners {
                    let mut p = PathBuilder::stroke(px(1.7));
                    p.move_to(point(px(x0), px(y0)));
                    p.line_to(point(px(x1), px(y1)));
                    p.line_to(point(px(x2), px(y2)));
                    if let Ok(path) = p.build() {
                        window.paint_path(path, color);
                    }
                }
            }
        },
    )
    .w(px(16.0))
    .h(px(16.0))
}

fn render_refresh_circle_icon(color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let cx: f32 = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
            let cy: f32 = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
            let r = 5.8f32;
            // Draw ~285 deg circular arc with smooth segments
            let steps = 18usize;
            let start_deg = -40.0f32;
            let sweep_deg = 285.0f32;
            let mut arc = PathBuilder::stroke(px(1.9));
            for i in 0..=steps {
                let rad = (start_deg + sweep_deg * (i as f32) / (steps as f32)).to_radians();
                let pt = point(px(cx + r * rad.cos()), px(cy + r * rad.sin()));
                if i == 0 {
                    arc.move_to(pt);
                } else {
                    arc.line_to(pt);
                }
            }
            if let Ok(path) = arc.build() {
                window.paint_path(path, color);
            }
            // Arrowhead at the start of the arc (upper-right)
            let tip_rad = start_deg.to_radians();
            let tx = cx + r * tip_rad.cos();
            let ty = cy + r * tip_rad.sin();
            let mut head = PathBuilder::stroke(px(1.9));
            head.move_to(point(px(tx - 3.6), px(ty + 0.4)));
            head.line_to(point(px(tx), px(ty)));
            head.line_to(point(px(tx - 0.6), px(ty - 3.6)));
            if let Ok(path) = head.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w(px(16.0))
    .h(px(16.0))
}

fn render_section_header(
    id: &'static str,
    label: &str,
    collapsed: bool,
    badge: Option<(i64, gpui::Rgba)>,
    pal: Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let arrow = if collapsed {
        chat_icon!("chevron-right", 16., pal.muted)
    } else {
        chat_icon!("chevron-down", 16., pal.muted)
    };
    let mut row = div()
        .id(id)
        .min_h(px(37.))
        .flex_shrink_0()
        .px(px(18.))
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
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_size(px(pal.metrics.get(Metric::Section)))
                .text_color(pal.muted)
                .child(arrow)
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .h(px(1.))
                .ml(px(14.))
                .mr(px(6.))
                .bg(pal.border),
        );

    if let Some((count, color)) = badge
        && count > 0
    {
        row = row.child(
            div()
                .min_w(px(18.0))
                .min_h(px(18.))
                .flex_shrink_0()
                .line_height(px(pal.metrics.get(Metric::Badge) + 4.))
                .px(px(5.0))
                .rounded_full()
                .bg(pal.badge_bg)
                .text_color(readable_tint(color, pal.badge_bg, pal.text))
                .font_weight(gpui::FontWeight::BOLD)
                .text_size(px(pal.metrics.get(Metric::Badge)))
                .flex()
                .items_center()
                .justify_center()
                .child(format!("{count}")),
        );
    }
    row
}

pub(crate) fn render_avatar_circle(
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
        .text_color(on_fill(bg))
        .text_size(px(pal.metrics.get(Metric::Initials).min(
            diameter
                * if initials.chars().count() > 1 {
                    0.42
                } else {
                    0.65
                },
        )))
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

fn relative_stamp(
    i18n: &seika_core::i18n::Localizer,
    dt: DateTime<Utc>,
    today: chrono::NaiveDate,
) -> String {
    let local = dt.with_timezone(&Local);
    let date = local.date_naive();
    let time = local.format("%H:%M").to_string();
    let label = if date == today {
        330
    } else if Some(date) == today.pred_opt() {
        331
    } else {
        332
    };
    i18n.t_fmt(
        label,
        &[
            ("time", &time),
            ("date", &date.format("%d.%m.%Y").to_string()),
        ],
    )
}

// Let GPUI fit the leading text in the actual font and reserve the suffix separately.
fn filename_parts(name: &str) -> (&str, &str) {
    use unicode_segmentation::UnicodeSegmentation;
    let keep = name
        .rsplit_once('.')
        .filter(|(base, ext)| !base.is_empty() && !ext.is_empty())
        .map_or(5, |(_, ext)| (ext.graphemes(true).count() + 5).min(12));
    let split = name
        .grapheme_indices(true)
        .rev()
        .nth(keep - 1)
        .map_or(0, |(index, _)| index);
    name.split_at(split)
}
fn filename_label(name: &str) -> gpui::Div {
    let (front, end) = filename_parts(name);
    div()
        .flex()
        .min_w_0()
        .items_center()
        .justify_center()
        .child(div().min_w_0().truncate().child(front.to_owned()))
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(end.to_owned()),
        )
}

fn day_label(
    i18n: &seika_core::i18n::Localizer,
    day: chrono::NaiveDate,
    today: chrono::NaiveDate,
) -> String {
    if day == today {
        i18n.t(412).to_owned()
    } else if Some(day) == today.pred_opt() {
        i18n.t(413).to_owned()
    } else {
        day.format("%d.%m.%Y").to_string()
    }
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

#[cfg(test)]
mod presentation_tests {
    use super::*;
    #[test]
    fn search_keeps_buttons_visible_in_a_narrow_chat() {
        assert_eq!(chat_search_layout(860., false), (244., true));
        assert_eq!(chat_search_layout(166., false), (66., false));
        assert_eq!(chat_search_layout(166., true), (106., false));
        for w in 150..500 {
            let (search, title) = chat_search_layout(w as f32, false);
            let reserved = if title { 236. } else { 100. };
            assert!(search + reserved <= w as f32);
        }
    }

    #[test]
    fn header_reserves_the_same_space_on_both_sides_of_the_pair() {
        for pip in [false, true] {
            assert!(fits_call_header(650., 160., 136., pip));
            assert!(!fits_call_header(649., 160., 136., pip));
            assert!(!fits_call_header(650., 160.5, 136., pip));
            assert!(!fits_call_header(650., 160., 137., pip));
        }
    }

    #[test]
    fn header_also_keeps_room_for_actions_with_a_short_name() {
        assert!(fits_call_header(450., 60., 136., false));
        assert!(!fits_call_header(493., 60., 136., true));
        assert!(fits_call_header(494., 60., 136., true));
    }

    #[test]
    fn muted_chats_come_last_by_time_even_with_manual_unread() {
        let chat = |hour, mute, unread, manual| {
            serde_json::from_value::<ChatSummary>(serde_json::json!({
                "id": uuid::Uuid::nil(), "kind":"direct","governance_mode":"owner",
                "last_message_at": format!("2026-12-28T{hour:02}:00:00Z"),
                "muted_until":mute, "unread_count":unread, "manual_unread":manual
            }))
            .unwrap()
        };
        let rows = [
            chat(5, -1, 2, false),
            chat(6, 101, 0, false),
            chat(1, 0, 1, false),
            chat(3, 100, 0, true),
            chat(4, -1, 0, true),
            chat(2, 0, 0, false),
        ];
        let mut list = rows.iter().collect::<Vec<_>>();
        sort_chats(&mut list, 100);
        let hours = |l: &[&ChatSummary]| {
            l.iter()
                .map(|c| c.last_message_at.unwrap().format("%H").to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(hours(&list), ["03", "01", "02", "06", "05", "04"]);
        sort_chats(&mut list, 101);
        assert_eq!(hours(&list), ["03", "01", "06", "02", "05", "04"]);
    }

    #[test]
    fn keeps_file_suffix_and_whole_graphemes() {
        for name in [
            "file",
            "x.rs",
            "отчёт за год 2026.xlsx",
            "hello 👩‍💻 notes.pdf",
            "archive.tar.gz",
        ] {
            let (start, end) = filename_parts(name);
            assert_eq!(format!("{start}{end}"), name);
            assert!(!end.starts_with('\u{200d}'));
        }
        assert_eq!(
            filename_parts("Предварительный отчёт 2026.xlsx").1,
            "2026.xlsx"
        );
    }
    #[test]
    fn calendar_days_use_local_dates() {
        use chrono::TimeZone;
        let dt = Local
            .with_ymd_and_hms(2025, 12, 31, 23, 59, 0)
            .unwrap()
            .to_utc();
        let today = dt.with_timezone(&Local).date_naive();
        let en = seika_core::i18n::Localizer::load(LanguagePref::En);
        assert_eq!(day_label(&en, today, today), "Today");
        assert_eq!(
            day_label(&en, today, today.succ_opt().unwrap()),
            "Yesterday"
        );
        assert_eq!(
            day_label(&en, today, today + chrono::Days::new(2)),
            today.format("%d.%m.%Y").to_string()
        );
        assert_eq!(relative_stamp(&en, dt, today), "today at 23:59");
        assert_eq!(
            relative_stamp(&en, dt, today.succ_opt().unwrap()),
            "yesterday at 23:59"
        );
        assert_eq!(
            relative_stamp(&en, dt, today + chrono::Days::new(2)),
            "31.12.2025 at 23:59"
        );
    }
}
