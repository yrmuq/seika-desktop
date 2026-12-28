use super::*;
use crate::theme::CustomColors;
use gpui::{AnyElement, Div, FontWeight, Rgba, svg};

fn round_button(bg: Rgba, pal: Palette) -> Div {
    div()
        .flex_shrink_0()
        .size(px(44.))
        .rounded_full()
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |d| d.bg(pal.item_hover))
}

fn action_row(pal: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .h(px(50.))
        .px(px(8.))
        .rounded(px(10.))
        .cursor_pointer()
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(move |d| d.bg(pal.item_hover))
}

pub(super) fn preference_row(
    icon: Option<&'static [u8]>,
    label: String,
    control: impl IntoElement,
    pal: Palette,
) -> Div {
    div()
        .min_h(px(60.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(12.))
        .py(px(7.))
        .border_t_1()
        .border_color(pal.divider)
        .when_some(icon, |d, icon| {
            d.child(
                svg()
                    .data(icon)
                    .size(px(19.))
                    .flex_shrink_0()
                    .text_color(pal.tint),
            )
        })
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(label),
        )
        .child(control)
}

impl SeikaApp {
    fn account_identity(&self, pal: Palette, large: bool) -> Div {
        let (name, login) = self
            .session
            .as_ref()
            .map(|s| (s.user.display_name.as_str(), s.user.username.as_str()))
            .unwrap_or((seika_core::APP_NAME, ""));
        let side = if large { 66. } else { 46. };
        let avatar = if let Some(image) = &self.my_avatar_image {
            img(image.for_size(side))
                .size(px(side))
                .rounded_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        } else {
            render_avatar_circle(name, side, false, false, pal).into_any_element()
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .size(px(side))
                    .child(avatar)
                    .when(large, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .right_0()
                                .rounded_full()
                                .size(px(18.))
                                .border_2()
                                .border_color(pal.surface)
                                .bg(pal.success),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(if large { 18. } else { 15. }))
                            .font_weight(FontWeight::BOLD)
                            .text_color(pal.text)
                            .child(name.to_string()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(pal.muted)
                            .child(format!("@{login}")),
                    ),
            )
    }

    pub(super) fn account_summary(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .text_color(pal.text)
            .child(
                div()
                    .flex()
                    .items_center()
                    .pb(px(20.))
                    .mb(px(10.))
                    .border_b_1()
                    .border_color(pal.divider)
                    .child(self.account_identity(pal, true))
                    .child(
                        round_button(pal.soft, pal)
                            .id("edit-profile")
                            .aria_label(self.i18n.t(292).to_string())
                            .child(chat_icon!("pencil", 20., pal.tint))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.editing_profile = true;
                                cx.notify();
                            })),
                    ),
            )
            .child(self.account_list(pal, cx, true))
            .child(
                action_row(pal)
                    .id("account-settings")
                    .child(chat_icon!("settings", 19., pal.muted))
                    .child(self.i18n.t(18).to_owned())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_modal();
                        this.show_settings(pal, window, cx);
                        cx.notify();
                    })),
            )
            .child(
                action_row(pal)
                    .id("account-signout")
                    .text_color(pal.danger)
                    .child(chat_icon!("log-out", 19., pal.danger))
                    .child(self.i18n.t(51).to_owned())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pending_confirm = Some(ConfirmAction::SignOut);
                        cx.notify();
                    })),
            )
    }

    fn max_profile_width(&self) -> f32 {
        (self.window_width - self.sidebar_width - 365.).clamp(260., 440.)
    }

    pub(crate) fn resize_profile(&mut self, x: f32) {
        self.config.peer_width =
            Some((self.window_width - x).clamp(260., self.max_profile_width()));
    }

    pub(crate) fn peer_panel_width(&self) -> f32 {
        if self.active_modal != Some(ActiveModal::PeerProfile)
            || self.call_fullscreen
            || self.window_width <= 1150.
            || self.window_width - self.sidebar_width < 625.
        {
            return 0.;
        }
        self.config
            .peer_width
            .unwrap_or(310.)
            .clamp(260., self.max_profile_width())
    }

    pub(super) fn peer_panel(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        let width = self.peer_panel_width();
        let mut content = div()
            .id("contact-details")
            .size_full()
            .overflow_y_scroll()
            .px(px(18.))
            .pb(px(30.))
            .child(
                div()
                    .h(px(68.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::BOLD)
                            .child(self.i18n.t(82).to_owned()),
                    )
                    .child(
                        round_button(pal.surface_alt, pal)
                            .id("close-contact")
                            .aria_label(self.i18n.t(69).to_string())
                            .child(chat_icon!("x", 20., pal.text))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_modal();
                                cx.notify();
                            })),
                    ),
            );
        if let Some(chat) = self
            .chats
            .iter()
            .find(|c| Some(c.id) == self.selected_chat_id)
        {
            let name = self.chat_display_title(chat);
            let online = self.chat_is_peer_online(chat);
            let me = self.session.as_ref().map(|s| s.user.id);
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .w_full()
                            .h(px(94.))
                            .relative()
                            .rounded(px(11.))
                            .overflow_hidden()
                            .bg(pal.soft)
                            .child(landscape(pal)),
                    )
                    .child(
                        div()
                            .mt(px(-47.))
                            .rounded_full()
                            .p(px(4.))
                            .bg(pal.chat_bg)
                            .child(self.chat_avatar(chat, &name, 96., online, pal)),
                    )
                    .child(
                        div()
                            .mt(px(8.))
                            .text_size(px(22.))
                            .font_weight(FontWeight::BOLD)
                            .child(name),
                    )
                    .child(
                        div()
                            .mt(px(5.))
                            .text_size(px(15.))
                            .text_color(pal.muted)
                            .child(self.i18n.t(if online { 336 } else { 337 }).to_owned()),
                    ),
            );
            if let Some(peer) = chat.members.iter().find(|m| Some(m.user_id) != me) {
                content = content.child(
                    div()
                        .mt(px(22.))
                        .rounded(px(12.))
                        .bg(pal.surface_alt)
                        .p(px(16.))
                        .flex()
                        .items_center()
                        .gap(px(14.))
                        .child(chat_icon!("user-round", 21., pal.tint))
                        .child(
                            div()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .text_color(pal.muted)
                                        .child(self.i18n.t(425).to_owned()),
                                )
                                .child(
                                    div()
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(format!("@{}", peer.username)),
                                ),
                        ),
                );
            }
        }
        div()
            .relative()
            .flex_shrink_0()
            .h_full()
            .bg(pal.chat_bg)
            .rounded_br(px(pal.window_radius))
            .text_color(pal.text)
            .border_l_1()
            .border_color(pal.divider)
            .when(width == 0., |d| {
                d.occlude()
                    .absolute()
                    .right_0()
                    .top_0()
                    .w(px(342.))
                    .max_w_full()
                    .shadow_lg()
            })
            .when(width > 0., |d| d.w(px(width)))
            .child(content)
            .when(width > 0., |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(px(5.))
                        .cursor_col_resize()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|app, _, _, cx| {
                                app.resize_peer = true;
                                cx.stop_propagation();
                            }),
                        ),
                )
            })
    }

    fn settings_width(&self) -> f32 {
        if self.prefs.embedded && self.prefs.dim {
            self.window_width
        } else {
            self.metrics
                .get(Metric::SettingsWidth)
                .min(self.window_width * 0.96)
        }
    }

    fn nav_width(&self) -> f32 {
        let width = self.settings_width();
        if width < 675. {
            return 64.;
        }
        let default = (width * 0.27).clamp(232., 328.);
        self.config
            .settings_nav_width
            .unwrap_or(default)
            .clamp(210., (width - 445.).clamp(210., 440.))
    }

    pub(crate) fn resize_preferences(&mut self, x: f32) {
        self.config.settings_nav_width =
            Some(x.clamp(210., (self.settings_width() - 445.).clamp(210., 440.)));
    }

    pub(super) fn settings_content_width(&self) -> f32 {
        (self.settings_width() - self.nav_width() - 48.).clamp(0., 798.)
    }

    fn select_page(&mut self, tab: SettingsTab) {
        if tab != SettingsTab::Sound {
            self.mic_test = None;
        }
        self.reset_numbers();
        self.active_field = ActiveField::None;
        self.logo_clicks = 0;
        self.hardware.menu = None;
        self.hardware.hold = None;
        self.hardware.testing = false;
        self.settings_tab = tab;
        self.open_settings_dropdown = None;
        self.fold.settings_bounce.reset();
        self.fold.settings_scroll.set_offset(point(px(0.), px(0.)));
    }

    pub(super) fn preferences_layout(
        &self,
        pal: Palette,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> Div {
        use SettingsTab::*;
        let width = self.nav_width();
        let compact = width < 100.;
        let mut pages = vec![
            (
                General,
                92,
                "settings-tab-general",
                include_bytes!("../../../assets/icons/settings.svg").as_slice(),
            ),
            (
                Themes,
                99,
                "settings-tab-themes",
                include_bytes!("../../../assets/icons/palette.svg"),
            ),
            (
                Sound,
                129,
                "settings-tab-sound",
                include_bytes!("../../../assets/icons/volume-2.svg"),
            ),
            (
                Camera,
                261,
                "settings-tab-camera",
                include_bytes!("../../../assets/icons/video.svg"),
            ),
            (
                Notifications,
                371,
                "settings-tab-notifications",
                include_bytes!("../../../assets/icons/bell.svg"),
            ),
            (
                About,
                93,
                "settings-tab-about",
                include_bytes!("../../../assets/icons/info.svg"),
            ),
        ];
        if self.config.dev_visible {
            pages.push((
                Dev,
                0,
                "tab-dev",
                include_bytes!("../../../assets/icons/shapes.svg"),
            ));
        }
        let mut title = String::new();
        let mut tabs = div()
            .id("settings-tabs")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(if compact { 6. } else { 14. }))
            .pb(px(24.))
            .child(
                div()
                    .id("preferences-user")
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(76.))
                    .mb(px(8.))
                    .px(px(10.))
                    .cursor_pointer()
                    .border_b_1()
                    .border_color(pal.divider)
                    .aria_label(self.i18n.t(82).to_string())
                    .hover(move |d| d.bg(pal.item_hover))
                    .when(!compact, |d| d.child(self.account_identity(pal, false)))
                    .child(chat_icon!("pencil", 17., pal.muted))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.dismiss_settings();
                        app.open_user_profile_modal();
                        app.editing_profile = true;
                        cx.notify();
                    })),
            );
        for (page, key, id, icon) in pages {
            let selected = self.settings_tab == page;
            let name = if page == Dev {
                "Dev".to_string()
            } else {
                self.i18n.t(key).to_string()
            };
            if selected {
                title = name.clone();
            }
            if page == Notifications {
                tabs = tabs.child(div().my(px(11.)).h(px(1.)).bg(pal.divider));
            }
            tabs = tabs.child(
                div()
                    .id(id)
                    .h(px(48.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(10.))
                    .aria_label(name.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.))
                    .cursor_pointer()
                    .text_color(if selected { pal.tint } else { pal.text })
                    .border_l(px(3.))
                    .border_color(if selected { pal.tint } else { gpui::rgba(0) })
                    .when(selected, |d| d.bg(pal.soft))
                    .when(!selected, |d| d.hover(move |d| d.bg(pal.item_hover)))
                    .when(compact, |d| d.justify_center())
                    .child(
                        svg()
                            .data(icon)
                            .size(px(20.))
                            .flex_shrink_0()
                            .text_color(if selected { pal.tint } else { pal.muted }),
                    )
                    .when(!compact, |d| {
                        d.child(div().min_w_0().truncate().child(name))
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.select_page(page);
                        cx.notify();
                    })),
            );
        }
        let nav = div()
            .relative()
            .flex_shrink_0()
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(pal.divider)
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .h(px(82.))
                    .items_center()
                    .gap(px(11.))
                    .pl(px(if compact { 10. } else { 16. }))
                    .cursor_move()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, ev: &MouseDownEvent, _, _| {
                            app.prefs.drag = Some(ev.position)
                        }),
                    )
                    .child(
                        round_button(pal.surface_alt, pal)
                            .id("back-settings")
                            .aria_label(self.i18n.t(60).to_owned())
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.exit_settings_page();
                                cx.notify();
                            }))
                            .child(chat_icon!("arrow-left", 21., pal.text)),
                    )
                    .when(!compact, |d| {
                        d.child(
                            div()
                                .text_size(px(22.))
                                .font_weight(FontWeight::BOLD)
                                .child(self.i18n.t(18).to_owned()),
                        )
                    }),
            )
            .child(tabs)
            .when(!compact && self.prefs.embedded && self.prefs.dim, |d| {
                d.child(
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .w(px(5.))
                        .h_full()
                        .cursor_col_resize()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.prefs.resizing = true;
                                cx.stop_propagation();
                            }),
                        ),
                )
            });
        let bounce = self.fold.settings_bounce.offset();
        let page = div()
            .id("settings-scroll")
            .track_scroll(&self.fold.settings_scroll)
            .relative()
            .when(bounce.abs() > 0.1, |d| d.top(px(bounce)))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .on_scroll(
                cx.listener(|app, ev: &ScrollEvent, _, cx| app.handle_settings_wheel(ev, cx)),
            )
            .child(
                div()
                    .w_full()
                    .min_h_full()
                    .flex()
                    .justify_center()
                    .px(px(24.))
                    .pb(px(36.))
                    .on_scroll(cx.listener(|app, ev: &ScrollEvent, _, cx| {
                        app.handle_settings_wheel(ev, cx);
                        cx.stop_propagation();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .max_w(px(798.))
                            .child(
                                div()
                                    .h(px(85.))
                                    .pt(px(31.))
                                    .text_size(px(27.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(title),
                            )
                            .child(body),
                    ),
            );
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .when(!self.prefs.dim, |d| d.bg(pal.chat_bg))
            .text_color(pal.text)
            .child(nav)
            .child(page)
    }

    pub(super) fn appearance_preview(&self, pal: Palette) -> Div {
        let wide = self.settings_content_width() > 460.;
        let time = |text: &str, color: Rgba| {
            div()
                .text_size(px(11.))
                .text_color(color)
                .child(text.to_owned())
        };
        div()
            .relative()
            .w_full()
            .rounded(px(11.))
            .overflow_hidden()
            .bg(pal.soft)
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(16.))
            .mb(px(16.))
            .text_size(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(landscape(pal))
            .child(
                div().flex().child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .p(px(10.))
                        .rounded(px(12.))
                        .bg(pal.bubble_in)
                        .text_color(pal.bubble_in_text)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .h(px(49.))
                                .px(px(10.))
                                .rounded(px(8.))
                                .bg(pal.attachment_bg)
                                .child(chat_icon!("file", 19., pal.attachment_text))
                                .child(
                                    div()
                                        .text_color(pal.attachment_text)
                                        .child(self.i18n.t(421).to_owned())
                                        .child(time(self.i18n.t(424), pal.attachment_muted)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(self.i18n.t(422).to_owned())
                                .when(wide, |d| d.child(time("16:32", pal.bubble_in_muted))),
                        ),
                ),
            )
            .child(
                div().flex().justify_end().child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(14.))
                        .min_h(px(40.))
                        .rounded(px(12.))
                        .bg(pal.bubble_out)
                        .text_color(pal.bubble_out_text)
                        .child(self.i18n.t(423).to_owned())
                        .when(wide, |d| {
                            d.child(time("16:33", pal.bubble_out_text))
                                .child(chat_icon!("check-check", 15., pal.bubble_out_text))
                        }),
                ),
            )
    }

    pub(super) fn theme_choices(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        use ThemePref::*;
        let options = [
            (Light, 49),
            (Dark, 50),
            (System, 48),
            (RoseWhite, 409),
            (RoseBlack, 410),
        ];
        let columns = if self.settings_content_width() >= 520. {
            5
        } else {
            3
        };
        let mut cards = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .py(px(8.))
            .border_t_1()
            .border_color(pal.divider)
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.i18n.t(47).to_string()),
            );
        let dark = Palette::resolve(Dark, true, CustomColors::default());
        for row in options.chunks(columns) {
            let mut line = div().flex().gap(px(9.));
            for &(pref, key) in row {
                let selected = pref == self.config.theme;
                let sample = Palette::resolve(pref, false, CustomColors::default());
                let layout = div()
                    .relative()
                    .flex()
                    .flex_col()
                    .p(px(8.))
                    .gap(px(6.))
                    .rounded(px(10.))
                    .h(px(54.))
                    .bg(sample.sidebar)
                    .overflow_hidden()
                    .when(pref == System, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right_0()
                                .top_0()
                                .w_1_2()
                                .h_full()
                                .rounded_r(px(9.))
                                .bg(dark.sidebar),
                        )
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(chat_icon!(
                            "picture-in-picture-2",
                            22.,
                            sample.tint
                        ))
                    })
                    .when(pref != System, |d| {
                        d.child(
                            div()
                                .rounded_full()
                                .bg(sample.attachment_bg)
                                .w(gpui::relative(0.55))
                                .h(px(16.)),
                        )
                        .child(
                            div().flex().justify_end().child(
                                div()
                                    .rounded_full()
                                    .bg(sample.accent)
                                    .w(gpui::relative(0.7))
                                    .h(px(16.)),
                            ),
                        )
                    })
                    .when(selected, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(2.))
                                .top(px(2.))
                                .rounded_full()
                                .p(px(2.))
                                .bg(pal.accent)
                                .child(chat_icon!("check", 17., pal.accent_text)),
                        )
                    });
                line = line.child(
                    div()
                        .id(("theme", key as usize))
                        .flex_1()
                        .min_w_0()
                        .rounded(px(14.))
                        .border_2()
                        .border_color(if selected { pal.tint } else { gpui::rgba(0) })
                        .bg(if selected { pal.soft } else { pal.sidebar })
                        .cursor_pointer()
                        .hover(move |d| d.border_color(pal.tint))
                        .p(px(6.))
                        .child(layout)
                        .child(
                            div()
                                .mt(px(7.))
                                .text_center()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(self.i18n.t(key).to_string()),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let dark = matches!(
                                window.appearance(),
                                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
                            );
                            this.set_theme(pref, dark);
                            this.open_settings_dropdown = None;
                            cx.notify();
                        })),
                );
            }
            cards = cards.child(line);
        }
        cards
    }

    pub(super) fn preview_choices(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        let mut choices = div()
            .flex()
            .border_1()
            .border_color(pal.divider)
            .rounded(px(8.))
            .p(px(3.));
        for n in 1..=4 {
            choices = choices.child(
                div()
                    .id(("lines", n as usize))
                    .h(px(38.))
                    .w(px(if self.settings_content_width() > 460. {
                        48.
                    } else {
                        36.
                    }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(n == self.config.preview_lines, |d| {
                        d.text_color(pal.tint).bg(pal.soft)
                    })
                    .hover(move |d| d.bg(pal.item_hover))
                    .child(n.to_string())
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.set_preview_lines(n);
                        cx.notify();
                    })),
            );
        }
        preference_row(None, self.i18n.t(370).to_owned(), choices, pal)
    }
}

// The same layered landscape backs the appearance sample and the contact header.
fn landscape(pal: Palette) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let p = |x: f32, y: f32| {
                bounds.origin
                    + point(
                        bounds.size.width * (x / 760.),
                        bounds.size.height * (y / 220.),
                    )
            };
            let radius = bounds.size.height * 0.25;
            window.paint_quad(quad(
                Bounds::new(p(510., 0.), size(radius * 2., radius * 2.)),
                radius,
                pal.chat_bg.opacity(0.8),
                Edges::default(),
                gpui::rgba(0),
                BorderStyle::default(),
            ));
            let mut layer = |points: &[(f32, f32)], color: Rgba| {
                let mut path = PathBuilder::fill();
                path.move_to(p(points[0].0, points[0].1));
                for &(x, y) in &points[1..] {
                    path.line_to(p(x, y));
                }
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            };
            layer(
                &[
                    (0., 164.),
                    (93., 71.),
                    (116., 89.),
                    (158., 43.),
                    (292., 150.),
                    (349., 104.),
                    (406., 125.),
                    (460., 84.),
                    (482., 101.),
                    (552., 83.),
                    (577., 90.),
                    (649., 13.),
                    (670., 45.),
                    (693., 26.),
                    (760., 83.),
                    (760., 220.),
                    (0., 220.),
                ],
                pal.tint.opacity(0.15),
            );
            layer(
                &[
                    (0., 53.),
                    (33., 64.),
                    (109., 105.),
                    (154., 88.),
                    (226., 133.),
                    (289., 129.),
                    (329., 160.),
                    (383., 141.),
                    (427., 155.),
                    (539., 107.),
                    (577., 121.),
                    (647., 74.),
                    (681., 93.),
                    (760., 47.),
                    (760., 220.),
                    (0., 220.),
                ],
                pal.tint.opacity(0.22),
            );
            layer(
                &[
                    (0., 116.),
                    (115., 146.),
                    (180., 164.),
                    (328., 171.),
                    (523., 164.),
                    (647., 135.),
                    (760., 94.),
                    (760., 220.),
                    (0., 220.),
                ],
                pal.tint.opacity(0.23),
            );
            layer(
                &[(0., 157.), (760., 157.), (760., 220.), (0., 220.)],
                pal.chat_bg.opacity(0.6),
            );
            layer(
                &[
                    (0., 106.),
                    (78., 125.),
                    (127., 152.),
                    (191., 179.),
                    (248., 187.),
                    (0., 202.),
                ],
                pal.tint.opacity(0.45),
            );
            layer(
                &[(760., 127.), (703., 138.), (632., 163.), (760., 172.)],
                pal.tint.opacity(0.45),
            );
            let mut birds = PathBuilder::stroke(px(1.6));
            for (x, y, k) in [(391., 57., 1.), (423., 38., 0.68), (374., 37., 0.68)] {
                birds.move_to(p(x, y));
                birds.curve_to(p(x + 15. * k, y + 5. * k), p(x + 8. * k, y - 2. * k));
                birds.curve_to(p(x + 28. * k, y - 4. * k), p(x + 20. * k, y - 4. * k));
            }
            if let Ok(path) = birds.build() {
                window.paint_path(path, pal.tint);
            }
            let mut ripples = PathBuilder::stroke(px(1.5));
            for (x, y, w) in [
                (236., 193., 78.),
                (265., 201., 125.),
                (364., 180., 40.),
                (275., 173., 34.),
                (567., 170., 54.),
                (145., 211., 154.),
                (343., 166., 27.),
            ] {
                ripples.move_to(p(x, y));
                ripples.line_to(p(x + w, y));
            }
            if let Ok(path) = ripples.build() {
                window.paint_path(path, pal.chat_bg.opacity(0.6));
            }
        },
    )
    .absolute()
    .inset_0()
}
