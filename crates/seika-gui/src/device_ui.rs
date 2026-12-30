use super::*;

impl SeikaApp {
    fn device_list(&self, kind: Kind, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .flex()
            .flex_col()
            .p(px(4.))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .rounded(px(10.))
            .shadow_md()
            .text_size(px(pal.metrics.get(Metric::Menu)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (i, (id, name)) in self
            .hardware
            .options(kind, self.i18n.t(260))
            .into_iter()
            .enumerate()
        {
            list = list.child(
                div()
                    .id(("device", i))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_color(if self.picked(kind) == id {
                        pal.accent
                    } else {
                        pal.text
                    })
                    .hover(|b| b.bg(pal.item_hover))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick_device(kind, id.clone());
                        cx.notify();
                    })),
            );
        }
        list
    }
    pub(super) fn stage_devices(
        &self,
        kind: Kind,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let compact = self.phone.panel_focused;
        div()
            .absolute()
            .map(|d| {
                if compact {
                    d.top(
                        px(super::call_window::TOOLBAR + 4. + self.panel_presets_height())
                            - self.menus.devices.shift(),
                    )
                } else {
                    d.bottom(px(48.) - self.menus.devices.shift())
                }
            })
            .left(px(-116.))
            .child(
                gpui::deferred(
                    gpui::anchored()
                        .anchor(if compact {
                            gpui::Anchor::TopLeft
                        } else {
                            gpui::Anchor::BottomLeft
                        })
                        .child(
                            div()
                                .id("stage-devices")
                                .map(|list| self.menus.devices.paint(list))
                                .occlude()
                                .w(px(272.))
                                .max_h(px(220.))
                                .overflow_y_scroll()
                                .child(self.device_list(kind, pal, cx)),
                        ),
                )
                .with_priority(2),
            )
    }
    pub(super) fn device_picker(
        &self,
        kind: Kind,
        label: u32,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let name = self
            .hardware
            .options(kind, self.i18n.t(260))
            .into_iter()
            .find(|(id, _)| id == self.picked(kind))
            .map(|(_, n)| n)
            .unwrap_or_else(|| self.i18n.t(260).to_string());
        let open = self.menus.devices.visible() == Some(kind);
        let width = (self.metrics.get(Metric::SettingsWidth) / 2. - 28.).clamp(240., 440.);
        let picker = div()
            .relative()
            .child(
                div()
                    .id(("pick-device", label as usize))
                    .w_full()
                    .min_h(px(38.))
                    .py(px(6.))
                    .flex_shrink_0()
                    .rounded(px(8.))
                    .px(px(10.))
                    .bg(pal.surface_alt)
                    .text_size(px(pal.metrics.get(Metric::Setting)))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child("⌄")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menus.settings.close();
                        this.menus.devices.toggle(kind);
                        cx.notify();
                    })),
            )
            .when(open, |d| {
                d.child(dropdown(
                    &self.menus.devices,
                    self.device_list(kind, pal, cx),
                    width,
                ))
            });
        render_settings_row(self.i18n.t(label).into(), picker, pal)
    }
    pub(super) fn render_camera(&self, pal: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        if !self.hardware.has_camera() {
            return div()
                .text_color(pal.muted)
                .child(self.i18n.t(264).to_owned())
                .into_any_element();
        }
        if self.hardware.editing {
            return self.camera_editor(pal, cx).into_any_element();
        }
        let testing = self.hardware.testing;
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(self.device_picker(Kind::Camera, 261, pal, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .text_size(px(pal.metrics.get(Metric::Action)))
                    .child(
                        div()
                            .id("edit-camera")
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .justify_center()
                            .rounded(px(8.))
                            .min_h(px(40.))
                            .py(px(6.))
                            .flex_shrink_0()
                            .px(px(16.))
                            .bg(pal.surface_alt)
                            .cursor_pointer()
                            .child(render_gear_icon(pal.text))
                            .child(self.i18n.t(265).to_owned())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.hardware.editing = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("test-camera")
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .min_h(px(40.))
                            .py(px(6.))
                            .flex_shrink_0()
                            .w(px(120.))
                            .bg(if testing { pal.danger } else { pal.accent })
                            .text_color(pal.accent_text)
                            .cursor_pointer()
                            .child(self.i18n.t(if testing { 263 } else { 262 }).to_owned())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.hardware.testing = !testing;
                                cx.notify();
                            })),
                    ),
            )
            .when(testing, |d| {
                d.child(
                    div().flex().justify_center().child(
                        div()
                            .w(px(360.))
                            .child(self.preview_camera(false, 204., cx)),
                    ),
                )
            })
            .into_any_element()
    }
    fn camera_editor(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.hardware.settings;
        let mut options = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .w(gpui::relative(0.43))
            .min_w_0()
            .text_size(px(pal.metrics.get(Metric::Setting)));
        for (i, id) in [
            "brightness",
            "contrast",
            "saturation",
            "hue",
            "balance",
            "sharpness",
        ]
        .into_iter()
        .enumerate()
        {
            let v = settings.levels[i];
            let t = if i == 5 {
                v as f32 / 100.
            } else {
                (v as f32 + 100.) / 200.
            };
            options = options.child(render_settings_row(
                self.i18n.t(266 + i as u32).into(),
                self.render_slider_control(id, SliderKind::Camera(i), format!("{v}%"), t, pal, cx),
                pal,
            ));
        }
        let mut aspects = div().flex().items_center().gap(px(4.));
        for (i, label) in [self.i18n.t(274), "16:9", "4:3", "1:1"]
            .into_iter()
            .enumerate()
        {
            let active = i as u8 == settings.aspect;
            aspects = aspects.child(
                div()
                    .id(("aspect", i))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if active { pal.accent } else { pal.surface_alt })
                    .text_color(if active { pal.accent_text } else { pal.text })
                    .child(label.to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let (w, h) = this.hardware.dimensions();
                        this.hardware.settings.aspect = i as u8;
                        this.hardware.settings.fit(w, h);
                        this.adjust_camera(true);
                        cx.notify();
                    })),
            );
        }
        options = options
            .child(render_settings_row(
                self.i18n.t(272).into(),
                self.preference_toggle("mirror", settings.mirror, pal, cx),
                pal,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(self.i18n.t(273).to_owned())
                    .child(aspects),
            )
            .child(
                div().flex().justify_end().child(
                    div()
                        .id("reset-camera")
                        .cursor_pointer()
                        .text_color(pal.danger)
                        .child(self.i18n.t(275).to_owned())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.hardware.settings = Default::default();
                            this.adjust_camera(true);
                            cx.notify();
                        })),
                ),
            );
        div()
            .flex()
            .gap(px(24.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(self.preview_camera(true, 320., cx))
                    .child(self.preview_camera(false, 210., cx)),
            )
            .child(options)
    }
    fn preview_camera(&self, raw: bool, height: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = div()
            .w_full()
            .h(px(height))
            .relative()
            .overflow_hidden()
            .rounded(px(10.))
            .bg(rgb(0x121317))
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(0xffffff));
        if self.hardware.failed {
            return panel.child(format!("[SEIKA-DESK-4009] {}", self.i18n.t(276)));
        }
        let Some(p) = &self.hardware.preview else {
            return panel.child("…");
        };
        let image = if raw { &p.raw } else { &p.final_image };
        let panel = panel.child(
            img(image.clone())
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Contain),
        );
        if !raw {
            return panel;
        }
        let bounds = self.hardware.bounds.clone();
        let [x, y, w, h] = self.hardware.settings.normalized(p.width, p.height);
        let (fw, fh) = (p.width as f32, p.height as f32);
        panel.child(
            div()
                .id("crop")
                .absolute()
                .inset_0()
                .cursor_move()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        this.hardware.begin_crop(ev.position);
                        cx.stop_propagation();
                    }),
                )
                .child(
                    canvas(
                        |_, _, _| {},
                        move |b, _, window, _| {
                            let scale =
                                (f32::from(b.size.width) / fw).min(f32::from(b.size.height) / fh);
                            let (iw, ih) = (fw * scale, fh * scale);
                            let origin = b.origin
                                + point(
                                    (b.size.width - px(iw)) / 2.,
                                    (b.size.height - px(ih)) / 2.,
                                );
                            let rect = |x, y, w, h| {
                                Bounds::new(origin + point(px(x), px(y)), size(px(w), px(h)))
                            };
                            bounds.set(Some(rect(0., 0., iw, ih)));
                            let (x, y, w, h) = (iw * x, ih * y, iw * w, ih * h);
                            for area in [
                                rect(0., 0., iw, y),
                                rect(0., y + h, iw, (ih - y - h).max(0.)),
                                rect(0., y, x, h),
                                rect(x + w, y, (iw - x - w).max(0.), h),
                            ] {
                                window.paint_quad(fill(area, gpui::rgba(0x00000099)));
                            }
                            let white = rgb(0xffffff);
                            window.paint_quad(quad(
                                rect(x, y, w, h),
                                px(0.),
                                Hsla::transparent_black(),
                                Edges::all(px(1.)),
                                white,
                                BorderStyle::Solid,
                            ));
                            for (u, v) in [(x, y), (x + w, y), (x, y + h), (x + w, y + h)] {
                                window.paint_quad(fill(rect(u - 4., v - 4., 8., 8.), white));
                            }
                        },
                    )
                    .size_full(),
                ),
        )
    }
}
