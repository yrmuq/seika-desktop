use super::*;
use gpui::{
    AnyWindowHandle, AppContext, WeakEntity, WindowBounds, WindowDecorations, WindowKind,
    WindowOptions,
};

#[derive(Default)]
pub(crate) struct Preferences {
    pub open: bool,
    pub width: f32,
    pub focused: bool,
    pub resizing: bool,
    handle: Option<AnyWindowHandle>,
    pub drag: Option<Point<Pixels>>,
    pub repeat: Option<Repeat>,
    pub popup: PopupMotion,
    pub color_motion: PopupMotion,
    pub(super) adding: Option<Box<accounts::AddingAccount>>,
}

#[derive(Default)]
pub(crate) struct PopupMotion {
    transition: Option<Transition>,
}

struct Transition {
    start: Instant,
    from: f32,
    closing: bool,
}

impl Transition {
    const CLOSE: Duration = Duration::from_millis(235);
    fn progress(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.start).as_secs_f32();
        if self.closing {
            (self.from - elapsed / Self::CLOSE.as_secs_f32()).max(0.)
        } else {
            (self.from + elapsed / 0.290).min(1.)
        }
    }
}

impl PopupMotion {
    pub fn remaining_close(&self) -> Duration {
        self.transition
            .as_ref()
            .filter(|t| t.closing)
            .map_or(Duration::ZERO, |t| {
                Transition::CLOSE.mul_f32(t.progress(Instant::now()))
            })
    }

    pub fn open(&mut self) {
        self.transition = Some(Transition {
            start: Instant::now(),
            from: 0.,
            closing: false,
        });
    }

    pub fn close(&mut self) {
        if self.closing() {
            return;
        }
        let start = Instant::now();
        let from = self.transition.as_ref().map_or(1., |t| t.progress(start));
        self.transition = Some(Transition {
            start,
            from,
            closing: true,
        });
    }

    pub fn animating(&self) -> bool {
        self.transition.is_some()
    }

    pub fn closing(&self) -> bool {
        self.transition.as_ref().is_some_and(|t| t.closing)
    }

    pub fn frame(&self) -> (f32, f32) {
        let Some(t) = &self.transition else {
            return (1., 1.);
        };
        Self::sample(t.progress(Instant::now()))
    }

    fn sample(t: f32) -> (f32, f32) {
        let alpha = (t / 0.82).min(1.);
        let scale = 1. + 0.12 * (t - 1.).powi(2) * (3.4 * (t - 1.) + 2.4);
        (scale, alpha * alpha * (3. - 2. * alpha))
    }

    pub fn finished_closing(&mut self) -> bool {
        let Some(t) = &self.transition else {
            return false;
        };
        let p = t.progress(Instant::now());
        let closed = t.closing && p <= 0.;
        if closed || (!t.closing && p >= 1.) {
            self.transition = None;
        }
        closed
    }
}

impl Preferences {
    pub(crate) fn adding_account(&self) -> bool {
        self.adding.is_some()
    }

    // The account card hands off its existing backdrop to the floating window.
    pub fn backdrop_opacity(&self) -> f32 {
        if self.closing() {
            self.popup.frame().1
        } else {
            1.
        }
    }

    pub fn closing(&self) -> bool {
        self.popup.closing()
    }
}

pub(crate) struct Repeat {
    key: Metric,
    up: bool,
    start: Instant,
    next: Instant,
}

struct SettingsView {
    owner: WeakEntity<SeikaApp>,
    requested: gpui::Size<Pixels>,
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Ok(Some(view)) = self.owner.update(cx, |app, cx| {
            if !app.prefs.open || app.prefs.handle != Some(window.window_handle()) {
                return None;
            }
            let size = app.settings_size(window, cx);
            if self.requested != size {
                self.requested = size;
                window.resize(size);
            }
            app.prefs.width = f32::from(window.viewport_size().width) - 32.;
            if app.prefs.popup.animating() || app.menus.animating() {
                app.ensure_anim_loop(cx);
            }
            Some(app.surface(window, true, cx).into_any_element())
        }) else {
            window.remove_window();
            return div().into_any_element();
        };
        view
    }
}

impl SeikaApp {
    pub(super) fn settings_size(&self, window: &Window, cx: &App) -> gpui::Size<Pixels> {
        let mut size = if self.prefs.adding.is_some() {
            let height = match (&self.challenge, self.auth_step) {
                (Some(_), _) if self.totp_qr_image.is_some() => 662.,
                (Some(_), _) => 368.,
                (_, AuthStep::Register) => 660.,
                _ => 540.,
            };
            size(px(468.), px(height))
        } else if self.hardware.editing {
            size(px(960.), px(654.))
        } else {
            size(
                px(self.metrics.get(Metric::SettingsWidth)),
                px(self.metrics.get(Metric::SettingsHeight)),
            )
        };
        size.width += px(32.);
        size.height += px(32.);
        if let Some(display) = window.display(cx) {
            let available = display.visible_bounds().size;
            size.width = size.width.min(available.width);
            size.height = size.height.min(available.height);
        }
        size
    }

    pub(crate) fn show_settings(
        &mut self,
        pal: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prefs.open {
            self.focus_preferences(cx);
            return;
        }
        self.open_settings_modal(pal);
        self.prefs = Preferences {
            open: true,
            focused: true,
            ..Default::default()
        };
        self.float_settings(window, cx);
    }

    pub(crate) fn focus_preferences(&self, cx: &mut Context<Self>) {
        if let Some(handle) = self.prefs.handle {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
    }

    pub(super) fn show_account_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs = Preferences {
            open: true,
            focused: true,
            adding: Some(Box::default()),
            ..Default::default()
        };
        self.float_settings(window, cx);
    }

    pub(super) fn move_settings(
        &mut self,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(start) = self.prefs.drag else { return };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.prefs.drag = None;
            return;
        }
        let delta = ev.position - start;
        if delta.x.abs() + delta.y.abs() < px(3.) {
            return;
        }
        self.prefs.drag = None;
        window.start_window_move();
        cx.notify();
    }

    fn float_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let requested = self.settings_size(window, cx);
        let mut origin =
            window.bounds().center() - point(requested.width / 2., requested.height / 2.);
        if let Some(display) = window.display(cx) {
            let area = display.visible_bounds();
            origin.x = origin.x.clamp(
                area.left(),
                (area.right() - requested.width).max(area.left()),
            );
            origin.y = origin.y.clamp(
                area.top(),
                (area.bottom() - requested.height).max(area.top()),
            );
        }
        let bounds = Bounds::new(origin, requested);
        let owner = cx.weak_entity();
        let display_id = window.display(cx).map(|d| d.id());
        let adding = self.prefs.adding.is_some();
        let kind = if adding { "AddAccount" } else { "Settings" };
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id,
                kind: WindowKind::Floating,
                titlebar: None,
                window_background: gpui::WindowBackgroundAppearance::Transparent,
                window_decorations: Some(WindowDecorations::Client),
                app_id: Some(format!("{}.{kind}", seika_core::APP_ID)),
                is_resizable: false,
                is_minimizable: false,
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx: &mut Context<SettingsView>| {
                    if let Some(app) = owner.upgrade() {
                        let handle = window.window_handle();
                        app.update(cx, |app, cx| {
                            if !app.prefs.open || app.prefs.adding.is_some() != adding {
                                window.remove_window();
                                return;
                            }
                            app.prefs.handle = Some(handle);
                            if adding {
                                app.select_field_end(ActiveField::Username);
                            }
                            app.prefs.focused = true;
                            app.prefs.popup.open();
                            window.set_client_inset(px(16.));
                            cx.notify();
                            window.focus(&app.focus_handle, cx);
                            window.set_window_title(&format!(
                                "{} · {}",
                                app.i18n.t(if adding { 321 } else { 18 }),
                                seika_core::APP_NAME
                            ));
                        });
                        cx.observe(&app, |_, _, cx| cx.notify()).detach();
                        cx.observe_release(&app, |_, _, cx| cx.notify()).detach();
                        cx.observe_window_activation(window, move |view, window, cx| {
                            let _ = view.owner.update(cx, |app, cx| {
                                app.prefs.focused = window.is_window_active();
                                if !app.prefs.focused {
                                    app.prefs.repeat = None;
                                    app.prefs.drag = None;
                                    app.menus.settings.close();
                                    app.menus.devices.close();
                                }
                                if !app.prefs.focused || !adding {
                                    app.active_field = ActiveField::None;
                                    app.password_visible = false;
                                } else if app.active_field == ActiveField::None {
                                    app.select_field_end(if app.challenge.is_some() {
                                        ActiveField::TotpCode
                                    } else {
                                        ActiveField::Username
                                    });
                                }
                                cx.notify();
                            });
                        })
                        .detach();
                        let parent = owner.clone();
                        window.on_window_should_close(cx, move |_, cx| {
                            parent
                                .update(cx, |app, cx| {
                                    if app.prefs.handle != Some(handle) {
                                        return true;
                                    }
                                    app.close_settings();
                                    app.ensure_anim_loop(cx);
                                    cx.notify();
                                    false
                                })
                                .unwrap_or(true)
                        });
                    }
                    SettingsView { owner, requested }
                })
            },
        );
        cx.spawn(async move |this, cx| {
            if opening.await.is_err() {
                let _ = this.update(cx, |app, cx| {
                    app.dismiss_settings();
                    app.error_banner = Some(format!("[SEIKA-DESK-5005] {}", app.i18n.t(286)));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn remove_settings_window(&self, cx: &mut Context<Self>) {
        if let Some(window) = self.prefs.handle {
            let _ = window.update(cx, |_, win, _| win.remove_window());
        }
    }

    pub(crate) fn dismiss_settings(&mut self) {
        if self.prefs.adding.is_some() {
            self.reset_account_form();
        }
        self.prefs = Preferences::default();
        self.active_field = ActiveField::None;
        self.dragging_field = None;
        self.dragging_slider = None;
        self.dragging_color = None;
        self.color_picker_target = None;
        self.menus.settings.close();
        self.menus.devices.close();
        self.hardware.editing = false;
        self.hardware.testing = false;
        self.mic_test = None;
    }

    pub(crate) fn exit_settings_page(&mut self) {
        if self.hardware.editing {
            self.hardware.editing = false;
        } else {
            self.close_settings();
        }
    }

    pub(crate) fn close_settings(&mut self) {
        if self.prefs.adding.is_some() {
            self.pending_auth_rx = None;
            self.password_visible = false;
        }
        self.prefs.popup.close();
        self.prefs.drag = None;
        self.prefs.repeat = None;
        self.prefs.resizing = false;
        self.menus.settings.close();
        self.menus.devices.close();
        if self.color_picker_target.is_some() {
            self.close_color_picker();
        }
    }

    fn step_metric(&mut self, key: Metric, up: bool) -> bool {
        let current = self.metrics.get(key) as u16;
        let next = key.stepped(current, up);
        if current == next || self.dev_invalid {
            return false;
        }
        self.numbers.insert(key, next.to_string());
        self.active_field = ActiveField::Number(key);
        self.sync_active_field();
        self.active_field = ActiveField::None;
        self.metrics.get(key) == f32::from(next)
    }
    pub(crate) fn press_metric(&mut self, key: Metric, up: bool) {
        let now = Instant::now();
        self.prefs.repeat = self.step_metric(key, up).then_some(Repeat {
            key,
            up,
            start: now,
            next: now + Duration::from_millis(500),
        });
    }
    pub(super) fn repeat_metric(&mut self) -> bool {
        let Some(press) = &mut self.prefs.repeat else {
            return false;
        };
        let now = Instant::now();
        if now < press.next {
            return false;
        }
        let ms = (150u64)
            .saturating_sub(press.start.elapsed().as_millis() as u64 / 15)
            .max(38);
        press.next = now + Duration::from_millis(ms);
        let (key, up) = (press.key, press.up);
        if !self.step_metric(key, up) {
            self.prefs.repeat = None;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_from_account_keeps_full_dimming_during_open() {
        let mut prefs = Preferences::default();
        prefs.popup.open();
        assert_eq!(prefs.backdrop_opacity(), 1.);
        prefs.popup.transition = Some(Transition {
            start: Instant::now(),
            from: 0.4,
            closing: true,
        });
        assert!(prefs.backdrop_opacity() < 1.);
    }

    #[test]
    fn popups_reverse_without_jumping_and_fade_before_dismissal() {
        let start = Instant::now();
        let opening = Transition {
            start,
            from: 0.,
            closing: false,
        };
        let reverse = start + Duration::from_millis(100);
        let closing = Transition {
            start: reverse,
            from: opening.progress(reverse),
            closing: true,
        };
        assert_eq!(closing.progress(reverse), opening.progress(reverse));
        assert_eq!(closing.progress(reverse + Duration::from_millis(250)), 0.);
        assert_eq!(PopupMotion::sample(1.), (1., 1.));
        assert_eq!(PopupMotion::sample(0.).1, 0.);
        assert!(PopupMotion::sample(0.55).0 > 1.);
        for i in 0..100 {
            let (s, a) = PopupMotion::sample(i as f32 / 100.);
            assert!((0.87..=1.025).contains(&s));
            assert!(a <= PopupMotion::sample((i + 1) as f32 / 100.).1);
        }
    }
}
