use super::*;

macro_rules! auth_icon {
    ($name:literal,$side:expr,$color:expr) => {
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

// A small alpha mask scales with the viewport. Only a change of accent needs a new texture.
pub(super) struct AuthBackground {
    color: u32,
    texture: Arc<RenderImage>,
}

impl AuthBackground {
    fn new(color: u32) -> Self {
        let gradient = RgbaImage::from_fn(160, 160, |x, y| {
            let x = (x as f32 / 159. - 0.10) / 0.75;
            let y = (y as f32 / 159. - 0.12) / 0.73;
            let alpha = (1. - x.hypot(y)).max(0.) * 0.15;
            image::Rgba([
                color as u8,
                (color >> 8) as u8,
                (color >> 16) as u8,
                (alpha * 255.).round() as u8,
            ])
        });
        Self {
            color,
            texture: Arc::new(RenderImage::new(smallvec![Frame::new(gradient)])),
        }
    }
}

impl SeikaApp {
    fn auth_field(&self, field: ActiveField, pal: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let (id, label, value, symbol) = match field {
            ActiveField::ServerUrl => (
                "input-server-url",
                455,
                &self.server_url_input,
                auth_icon!("server", 19., pal.muted),
            ),
            ActiveField::Username => (
                "input-username",
                5,
                &self.username_input,
                auth_icon!("user-round", 19., pal.muted),
            ),
            ActiveField::Password => (
                "input-password",
                7,
                &self.password_input,
                auth_icon!("lock-keyhole", 19., pal.muted),
            ),
            ActiveField::InviteCode => (
                "input-invite",
                8,
                &self.invite_input,
                auth_icon!("key-round", 19., pal.muted),
            ),
            ActiveField::TotpCode => (
                "input-totp",
                9,
                &self.totp_input,
                auth_icon!("shield-check", 19., pal.muted),
            ),
            _ => unreachable!("authentication field"),
        };
        let password = field == ActiveField::Password;
        let active = field == self.active_field;
        let input = self
            .render_compact_input_styled(
                id,
                "",
                value,
                password && !self.password_visible,
                field,
                true,
                pal,
                cx,
            )
            .into_any_element();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(px(pal.metrics.get(Metric::Field) - 1.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .line_height(px((pal.metrics.get(Metric::Field) - 1.) * 1.4))
                    .text_color(pal.muted)
                    .child(self.i18n.t(label).to_owned()),
            )
            .child(
                div()
                    .min_h(px(48.))
                    .flex()
                    .items_center()
                    .pl(px(13.))
                    .pr(px(if password { 3. } else { 13. }))
                    .gap(px(11.))
                    .rounded(px(8.))
                    .border_1()
                    .cursor_text()
                    .bg(pal.surface_alt)
                    .border_color(if active { pal.accent } else { pal.surface_alt })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.select_field_end(field);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }),
                    )
                    .child(symbol)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(input),
                    )
                    .when(password, |row| {
                        row.child(
                            div()
                                .id("auth-password-toggle")
                                .size(px(42.))
                                .flex_shrink_0()
                                .aria_label(
                                    self.i18n
                                        .t(if self.password_visible { 454 } else { 453 })
                                        .to_owned(),
                                )
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.item_hover))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.password_visible = !this.password_visible;
                                    if this.active_field != ActiveField::Password {
                                        this.select_field_end(ActiveField::Password);
                                    }
                                    cx.notify();
                                }))
                                .child(if self.password_visible {
                                    auth_icon!("eye-off", 21., pal.muted)
                                } else {
                                    auth_icon!("eye", 21., pal.muted)
                                }),
                        )
                    }),
            )
    }

    fn auth_control(
        &self,
        key: &'static str,
        label: u32,
        primary: bool,
        pal: Palette,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(key)
            .w_full()
            .min_h(px(49.))
            .py(px(8.))
            .flex_shrink_0()
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .font_weight(gpui::FontWeight::BOLD)
            .text_size(px((pal.metrics.get(Metric::AuthAction) - 1.).max(8.)))
            .when(primary, |button| {
                button.bg(pal.accent).text_color(pal.accent_text)
            })
            .when(!primary, |button| {
                button.text_color(pal.tint).hover(|s| s.bg(pal.soft))
            })
            .child(self.i18n.t(label).to_owned())
    }

    fn auth_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_auth_rx = None;
        self.password_visible = false;
        self.set_auth_error(None);
        if self.challenge.take().is_some() {
            self.totp_input.clear();
            if let Some(old) = self.totp_qr_image.take() {
                self.retired_images.push(old);
            }
            self.select_field_end(ActiveField::Password);
            window.focus(&self.focus_handle, cx);
        } else {
            self.auth_step = AuthStep::Choose;
            self.active_field = ActiveField::None;
        }
        cx.notify();
    }

    fn choose_auth(&mut self, step: AuthStep, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_auth_rx.is_some() {
            return;
        }
        if self.session.is_none() {
            self.renewal = accounts::Renewal::default();
        }
        self.auth_step = step;
        self.password_visible = false;
        if step == AuthStep::Register {
            self.registration_gender = None;
        }
        self.set_auth_error(None);
        self.select_field_end(if self.server_url_input.trim().is_empty() {
            ActiveField::ServerUrl
        } else {
            ActiveField::Username
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn account_form_title(&self) -> String {
        self.i18n
            .t(if self.challenge.is_some() { 456 } else { 321 })
            .to_owned()
    }

    pub(crate) fn auth_form(
        &self,
        card: gpui::Div,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let choosing = self.auth_step == AuthStep::Choose && self.challenge.is_none();
        let register = self.auth_step == AuthStep::Register;
        let mut card = card.when_some(self.auth_error(), |card, err| {
            card.child(
                div()
                    .mb(px(14.))
                    .p(px(10.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(pal.danger)
                    .text_color(pal.danger)
                    .text_size(px(pal.metrics.get(Metric::AuthText)))
                    .child(err.clone()),
            )
        });
        if let Some(challenge) = &self.challenge {
            if let Some(qr) = &self.totp_qr_image {
                card = card.child(
                    div()
                        .p(px(12.))
                        .mb(px(14.))
                        .rounded(px(10.))
                        .bg(gpui::rgb(0xffffff))
                        .flex()
                        .justify_center()
                        .child(
                            img(qr.clone())
                                .size(px(210.))
                                .object_fit(ObjectFit::Contain),
                        ),
                );
            }
            if let Some(secret) = &challenge.totp_secret {
                let copy = secret.clone();
                card = card.child(
                    div()
                        .id("copy-totp-secret")
                        .p(px(10.))
                        .mb(px(14.))
                        .rounded(px(8.))
                        .bg(pal.surface_alt)
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                        }))
                        .child(
                            div()
                                .text_size(px(pal.metrics.get(Metric::Hint)))
                                .text_color(pal.muted)
                                .child(self.i18n.t(11).to_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(pal.metrics.get(Metric::AuthText)))
                                .child(secret.clone()),
                        ),
                );
            }
            card = card
                .child(self.auth_field(ActiveField::TotpCode, pal, cx))
                .child(
                    self.auth_control("btn-verify-totp", 10, true, pal)
                        .mt(px(23.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.submit_totp();
                            cx.notify();
                        })),
                )
                .child(
                    self.auth_control("btn-back-totp", 60, false, pal)
                        .mt(px(5.))
                        .on_click(cx.listener(|this, _, window, cx| this.auth_back(window, cx))),
                );
        } else if choosing {
            if self.session.is_none() && self.config.refresh_token.is_some() {
                card = card.child(
                    self.auth_control("btn-retry-session", 252, false, pal)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.try_restore_session();
                            cx.notify();
                        })),
                );
            }
            card = card
                .child(self.account_list(pal, cx, false))
                .child(
                    self.auth_control("btn-choose-login", 3, true, pal)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.choose_auth(AuthStep::Login, window, cx)
                        })),
                )
                .child(
                    self.auth_control("btn-choose-register", 4, false, pal)
                        .mt(px(5.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.choose_auth(AuthStep::Register, window, cx)
                        })),
                );
        } else {
            let fields = div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(self.auth_field(ActiveField::ServerUrl, pal, cx))
                .child(self.auth_field(ActiveField::Username, pal, cx))
                .child(self.auth_field(ActiveField::Password, pal, cx))
                .when(register, |fields| {
                    fields
                        .child(self.gender_picker(true, pal, cx))
                        .child(self.auth_field(ActiveField::InviteCode, pal, cx))
                });
            card = card
                .child(fields)
                .child(
                    self.auth_control("btn-submit-auth", if register { 4 } else { 3 }, true, pal)
                        .mt(px(23.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.submit_auth();
                            cx.notify();
                        })),
                )
                .child(
                    self.auth_control(
                        "btn-switch-auth",
                        if register { 452 } else { 451 },
                        false,
                        pal,
                    )
                    .mt(px(5.))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_auth(
                            if register {
                                AuthStep::Login
                            } else {
                                AuthStep::Register
                            },
                            window,
                            cx,
                        )
                    })),
                );
        }
        card
    }

    pub(super) fn render_auth_view(
        &self,
        pal: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut background = self.auth_background.borrow_mut();
        if background
            .as_ref()
            .is_some_and(|bg| bg.color != pal.accent_hex)
            && let Some(old) = background.take()
        {
            let _ = window.drop_image(old.texture);
        }
        let texture = background
            .get_or_insert_with(|| AuthBackground::new(pal.accent_hex))
            .texture
            .clone();
        let choosing = self.auth_step == AuthStep::Choose && self.challenge.is_none();
        let register = self.auth_step == AuthStep::Register;
        let (title, title_size) = if choosing {
            (seika_core::APP_NAME, pal.metrics.get(Metric::Brand))
        } else {
            (
                self.i18n.t(if self.challenge.is_some() {
                    456
                } else if register {
                    4
                } else {
                    450
                }),
                pal.metrics.get(Metric::AuthTitle) + 2.,
            )
        };

        let card = div()
            .relative()
            .flex()
            .flex_col()
            .w(px(410.))
            .max_w(gpui::relative(0.94))
            .flex_shrink_0()
            .p(px(32.))
            .rounded(px(15.))
            .bg(pal.surface)
            .text_color(pal.text)
            .shadow(vec![
                gpui::BoxShadow::new(px(0.), px(13.), gpui::rgba(0x112b5520).into())
                    .blur_radius(px(66.)),
            ])
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .mb(px(21.))
                    .when_some(self.app_icon_image.as_ref(), |head, icon| {
                        head.child(
                            img(icon.clone())
                                .size(px(50.))
                                .object_fit(ObjectFit::Contain),
                        )
                    })
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_size(px(title_size))
                            .line_height(px(title_size * 1.35))
                            .child(title.to_owned()),
                    ),
            )
            .when(!choosing, |card| {
                card.child(
                    div()
                        .id("btn-back-auth")
                        .absolute()
                        .top(px(13.))
                        .right(px(13.))
                        .aria_label(self.i18n.t(60).to_owned())
                        .size(px(44.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(pal.item_hover))
                        .on_click(cx.listener(|this, _, window, cx| this.auth_back(window, cx)))
                        .child(auth_icon!(
                            "x",
                            pal.metrics.get(Metric::AuthBack) + 2.,
                            pal.text
                        )),
                )
            });
        let card = self.auth_form(card, pal, cx);
        div()
            .size_full()
            .relative()
            .rounded_b(px(pal.window_radius))
            .bg(pal.bg)
            .child(
                img(texture)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded_b(px(pal.window_radius))
                    .object_fit(ObjectFit::Fill),
            )
            .child(
                div()
                    .id("auth-scroll")
                    .relative()
                    .size_full()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .min_h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .py(px(22.))
                            .child(card),
                    ),
            )
    }
}
