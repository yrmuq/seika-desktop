use super::*;
use gpui::{
    AnyWindowHandle, AppContext, WeakEntity, WindowBounds, WindowDecorations, WindowKind,
    WindowOptions,
};

#[derive(Default)]
pub(crate) struct Preferences {
    pub open: bool,
    pub dim: bool,
    pub embedded: bool,
    pub offset: Point<Pixels>,
    pub focused: bool,
    pub resizing: bool,
    handle: Option<AnyWindowHandle>,
    pub drag: Option<Point<Pixels>>,
    pub repeat: Option<Repeat>,
    slide: Option<Slide>,
}

struct Slide {
    start: Instant,
    from: f32,
    closing: bool,
}

impl Slide {
    fn progress(&self, now: Instant) -> f32 {
        let delta = now.duration_since(self.start).as_secs_f32() / 0.225;
        if self.closing {
            (self.from - delta).max(0.)
        } else {
            (self.from + delta).min(1.)
        }
    }
}

impl Preferences {
    pub fn sliding(&self) -> bool {
        self.slide.is_some()
    }

    pub fn closing(&self) -> bool {
        self.slide.as_ref().is_some_and(|s| s.closing)
    }

    pub fn reveal(&self) -> f32 {
        let Some(slide) = &self.slide else { return 1. };
        let t = slide.progress(Instant::now());
        t * t * (3. - 2. * t)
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
        let mut size = if self.hardware.editing {
            size(px(960.), px(654.))
        } else {
            size(
                px(self.metrics.get(Metric::SettingsWidth)),
                px(self.metrics.get(Metric::SettingsHeight)),
            )
        };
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
        if let Some(handle) = self.prefs.handle
            && handle.update(cx, |_, w, _| w.activate_window()).is_ok()
        {
            return;
        }
        if self.prefs.open {
            return;
        }
        self.open_settings_modal(pal);
        self.prefs = Preferences {
            open: true,
            embedded: true,
            dim: true,
            focused: true,
            slide: Some(Slide {
                start: Instant::now(),
                from: 0.,
                closing: false,
            }),
            ..Default::default()
        };
        window.focus(&self.focus_handle, cx);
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
        if self.prefs.embedded && self.prefs.dim && !self.hardware.editing {
            let view = super::titlebar::content_size(window);
            let panel = self.settings_size(window, cx);
            let w = panel.width.min(view.width * 0.96);
            let h = panel.height.min(view.height * 0.94);
            let top = window.viewport_size().height - view.height;
            self.prefs.offset = point(
                start.x - start.x.min(w * 0.7) - (view.width - w) / 2.,
                start.y - top - px(36.) - (view.height - h) / 2.,
            );
        }
        self.prefs.slide = None;
        self.prefs.dim = false;
        if self.prefs.embedded {
            self.prefs.drag = Some(ev.position);
            self.prefs.offset += delta;
        } else {
            self.prefs.drag = None;
            window.start_window_move();
        }
        cx.notify();
    }
    pub(super) fn release_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prefs.drag.is_none() || !self.prefs.embedded || self.prefs.dim {
            return;
        }
        let viewport = super::titlebar::content_size(window);
        let size = self.settings_size(window, cx);
        let offset = self.prefs.offset;
        if offset.x.abs() * 2. + size.width.min(viewport.width * 0.96) > viewport.width + px(18.)
            || offset.y.abs() * 2. + size.height.min(viewport.height * 0.94)
                > viewport.height + px(18.)
        {
            self.float_settings(window, cx);
        }
    }

    fn float_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let requested = self.settings_size(window, cx);
        let bounds = Bounds::new(
            window.bounds().center() - point(requested.width / 2., requested.height / 2.)
                + point(
                    px(0.),
                    (window.viewport_size().height - super::titlebar::content_size(window).height)
                        / 2.,
                )
                + self.prefs.offset,
            requested,
        );
        let owner = cx.weak_entity();
        let display_id = window.display(cx).map(|d| d.id());
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id,
                kind: WindowKind::Floating,
                titlebar: None,
                window_decorations: Some(WindowDecorations::Client),
                app_id: Some(format!("{}.Settings", seika_core::APP_ID)),
                is_resizable: false,
                is_minimizable: false,
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx: &mut Context<SettingsView>| {
                    if let Some(app) = owner.upgrade() {
                        let handle = window.window_handle();
                        app.update(cx, |app, cx| {
                            app.prefs.handle = Some(handle);
                            app.prefs.embedded = false;
                            cx.notify();
                            window.focus(&app.focus_handle, cx);
                            window.set_window_title(app.i18n.t(18));
                        });
                        cx.observe(&app, |_, _, cx| cx.notify()).detach();
                        cx.observe_release(&app, |_, _, cx| cx.notify()).detach();
                        cx.observe_window_activation(window, |view, window, cx| {
                            let _ = view.owner.update(cx, |app, cx| {
                                app.prefs.focused = window.is_window_active();
                                if !app.prefs.focused {
                                    app.prefs.repeat = None;
                                    app.prefs.drag = None;
                                    app.open_settings_dropdown = None;
                                    app.hardware.menu = None;
                                }
                                app.active_field = ActiveField::None;
                                cx.notify();
                            });
                        })
                        .detach();
                        let parent = owner.clone();
                        window.on_window_should_close(cx, move |_, cx| {
                            let _ = parent.update(cx, |app, cx| {
                                if app.prefs.handle == Some(handle) {
                                    app.dismiss_settings();
                                    cx.notify();
                                }
                            });
                            true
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

    pub(crate) fn dismiss_settings(&mut self) {
        self.prefs = Preferences::default();
        self.active_field = ActiveField::None;
        self.dragging_field = None;
        self.dragging_slider = None;
        self.dragging_color = None;
        self.color_picker_target = None;
        self.open_settings_dropdown = None;
        self.hardware.menu = None;
        self.hardware.editing = false;
        self.hardware.testing = false;
        self.mic_test = None;
    }

    pub(crate) fn exit_settings_page(&mut self) {
        if self.hardware.editing {
            self.hardware.editing = false;
        } else if self.prefs.embedded && self.prefs.dim {
            if !self.prefs.closing() {
                let start = Instant::now();
                let from = self
                    .prefs
                    .slide
                    .as_ref()
                    .map_or(1., |slide| slide.progress(start));
                self.prefs.slide = Some(Slide {
                    start,
                    from,
                    closing: true,
                });
                self.prefs.drag = None;
                self.prefs.repeat = None;
                self.prefs.resizing = false;
            }
        } else {
            self.dismiss_settings();
        }
    }

    pub(super) fn step_settings(&mut self) {
        let Some(slide) = &self.prefs.slide else {
            return;
        };
        let t = slide.progress(Instant::now());
        if slide.closing && t <= 0. {
            self.dismiss_settings();
        } else if !slide.closing && t >= 1. {
            self.prefs.slide = None;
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
    fn slide_can_reverse_midway_without_jumping() {
        let start = Instant::now();
        let opening = Slide {
            start,
            from: 0.,
            closing: false,
        };
        let reverse = start + Duration::from_millis(90);
        assert_eq!(opening.progress(start), 0.);
        assert_eq!(opening.progress(start + Duration::from_millis(230)), 1.);
        let closing = Slide {
            start: reverse,
            from: opening.progress(reverse),
            closing: true,
        };
        assert!((closing.progress(reverse) - 0.4).abs() < 0.001);
        assert!(closing.progress(reverse + Duration::from_millis(30)) < closing.from);
        assert_eq!(closing.progress(reverse + Duration::from_millis(92)), 0.);
    }
}
