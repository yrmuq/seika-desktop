use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::app::{SeikaApp, motion::Menu, titlebar};
use crate::metrics::Metric;
use crate::theme::Palette;
use crate::workspace::{
    render_mic_icon, render_monitor_icon, render_speaker_icon, render_stop_ring,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AppContext, Bounds, Context, InteractiveElement, IntoElement, MouseButton, ObjectFit,
    ParentElement, PathBuilder, Pixels, Render, RenderImage, Size, StatefulInteractiveElement,
    Styled, StyledImage, Window, WindowBounds, WindowOptions, canvas, div, img, point, px, rgb,
    size,
};
use gpui::{WeakEntity, rgba};
use uuid::Uuid;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum Volume {
    Voice,
    Stream,
}

const RAIL: f32 = 96.;

fn percent_at(offset: Pixels) -> u16 {
    (f32::from(offset) / RAIL * 200.).round().clamp(0., 200.) as u16
}

pub(crate) struct PipWindowView {
    frame: titlebar::WindowFrame,
    focus: gpui::FocusHandle,
    geometry: Geometry,
    volume: Menu<Volume>,
    dragging: bool,
    rail_left: Rc<Cell<Pixels>>,
    owner: WeakEntity<SeikaApp>,
    connection: Uuid,
    open_flag: Arc<AtomicBool>,
    sources: Vec<String>,
    next_label: String,
    retired: Option<Arc<RenderImage>>,
    current_tile: Option<(String, u64, Arc<RenderImage>)>,
}

impl Drop for PipWindowView {
    fn drop(&mut self) {
        self.open_flag.store(false, Ordering::Relaxed);
    }
}

impl PipWindowView {
    fn start(
        &mut self,
        close_requested: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_frame(false, cx);
        window.focus(&self.focus, cx);
        cx.on_release(|view, cx| view.save_dimensions(cx)).detach();

        cx.spawn_in(window, async move |this, cx| {
            let mut last = Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
                if close_requested.load(Ordering::Relaxed) {
                    let _ = cx.update(|window, _| {
                        window.remove_window();
                    });
                    break;
                }
                let now = Instant::now();
                let dt = now.duration_since(last).as_secs_f32().min(0.033);
                last = now;
                let keep_going = this.update(cx, |view, cx| {
                    if view
                        .geometry
                        .pending
                        .is_some_and(|(at, _)| at.elapsed() >= Duration::from_millis(300))
                    {
                        view.save_dimensions(cx);
                    }
                    let mut changed = view.refresh_frame(false, cx);
                    changed |= view.volume.step(dt);
                    changed |= view.frame.pip_controls.step(dt);
                    if changed {
                        cx.notify();
                    }
                    view.sources.is_empty()
                });
                if matches!(keep_going, Ok(true)) {
                    let _ = cx.update(|window, _| window.remove_window());
                    break;
                }
                if keep_going.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn refresh_frame(&mut self, cycle: bool, cx: &mut Context<Self>) -> bool {
        let Some(owner) = self.owner.upgrade() else {
            self.sources.clear();
            return true;
        };
        let app = owner.read(cx);
        if app.phone.connection != Some(self.connection) {
            self.sources.clear();
            return true;
        }
        let mut sources: Vec<_> = app
            .video_tiles
            .values()
            .filter(|t| t.is_screen)
            .map(|t| t.id.clone())
            .collect();
        sources.sort_by(|a, b| {
            a.starts_with("local:")
                .cmp(&b.starts_with("local:"))
                .then(a.cmp(b))
        });
        let changed = self.sources != sources;
        self.sources = sources;
        if self.sources.is_empty() {
            return changed;
        }
        let idx = self
            .current_tile
            .as_ref()
            .and_then(|(id, _, _)| self.sources.iter().position(|k| k == id))
            .unwrap_or(0);
        let id = &self.sources[(idx + usize::from(cycle)) % self.sources.len()];
        let frame = &app.video_tiles[id];
        if self
            .current_tile
            .as_ref()
            .is_some_and(|(key, seq, _)| key == id && *seq == frame.seq)
        {
            return changed;
        }
        if self
            .current_tile
            .as_ref()
            .is_some_and(|(key, _, _)| key != id)
        {
            self.dragging = false;
            self.volume.clear();
        }
        if self.retired.is_none() {
            self.retired = self.current_tile.take().map(|t| t.2);
        }
        self.current_tile = Some((frame.id.clone(), frame.seq, frame.image.clone()));
        true
    }

    fn save_dimensions(&mut self, cx: &mut gpui::App) {
        let Some((_, content)) = self.geometry.pending.take() else {
            return;
        };
        let width = f32::from(content.width) as u16;
        let height = f32::from(content.height) as u16;
        let _ = self.owner.update(cx, |app, cx| {
            if (app.config.pip_width, app.config.pip_height) == (width, height) {
                return;
            }
            app.config.pip_width = width;
            app.config.pip_height = height;
            app.numbers.insert(Metric::PipWidth, width.to_string());
            app.numbers.insert(Metric::PipHeight, height.to_string());
            if app.config.save().is_err() {
                app.error_banner = Some(format!("[SEIKA-DESK-5003] {}", app.i18n.t(149)));
            }
            cx.notify();
        });
    }
}

fn toggle_level(current: u16, saved: &mut Option<u16>) -> u16 {
    if current == 0 {
        saved.take().unwrap_or(100)
    } else {
        *saved = Some(current);
        0
    }
}

impl PipWindowView {
    fn sender(&self) -> Option<&str> {
        self.current_tile.as_ref()?.0.strip_suffix(":screen")
    }

    fn update_call(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut SeikaApp, &str)) {
        let Some(sender) = self.sender() else { return };
        let _ = self.owner.update(cx, |app, cx| {
            if app.phone.connection == Some(self.connection) {
                f(app, sender);
                cx.notify();
            }
        });
    }

    fn adjust(&self, x: Pixels, cx: &mut Context<Self>) {
        let Some(volume) = self.volume.active() else {
            return;
        };
        let level = percent_at(x - self.rail_left.get());
        self.update_call(cx, |app, sender| match volume {
            Volume::Voice => app.set_voice_level(level),
            Volume::Stream => app.set_stream_level(sender, level),
        });
    }

    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.dragging) && self.volume.active() == Some(Volume::Voice) {
            self.update_call(cx, |app, _| {
                let _ = app.config.save();
            });
        }
    }

    fn show_volume(&mut self, volume: Option<Volume>, cx: &mut Context<Self>) {
        if !self.dragging && self.volume.active() != volume {
            if let Some(channel) = volume {
                self.volume.show(channel);
            } else {
                self.volume.close();
            }
            cx.notify();
        }
    }

    fn slider(
        &self,
        volume: Volume,
        level: u16,
        label: String,
        compact: bool,
        pal: Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let left = self.rail_left.clone();
        let fill = RAIL * f32::from(level.min(200)) / 200.;
        let icon = match volume {
            Volume::Voice => render_speaker_icon(level == 0, pal.text).into_any_element(),
            Volume::Stream => render_monitor_icon(pal.text, Some(level == 0)).into_any_element(),
        };
        div()
            .id("pip-volume")
            .relative()
            .top(self.volume.shift())
            .map(|slider| self.volume.paint(slider))
            .aria_label(format!("{label} {level}%"))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(4.))
            .rounded_full()
            .border_1()
            .border_color(pal.border)
            .bg(pal.surface)
            .text_color(pal.text)
            .h(px(if compact { 32. } else { 38. }))
            .w(px(190.))
            .child(
                div()
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon),
            )
            .child(
                div()
                    .id("pip-rail")
                    .relative()
                    .flex()
                    .items_center()
                    .w(px(RAIL + 12.))
                    .h(px(if compact { 30. } else { 34. }))
                    .px(px(6.))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, ev: &gpui::MouseDownEvent, _, cx| {
                            view.dragging = true;
                            view.adjust(ev.position.x, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(RAIL))
                            .h(px(4.))
                            .rounded_full()
                            .bg(pal.border)
                            .child(
                                canvas(
                                    |_, _, _| {},
                                    move |bounds, _, _, _| left.set(bounds.origin.x),
                                )
                                .absolute()
                                .size_full(),
                            )
                            .child(div().h_full().w(px(fill)).rounded_full().bg(pal.accent))
                            .child(
                                div()
                                    .absolute()
                                    .left(px(fill - 6.))
                                    .top(px(-4.))
                                    .size(px(12.))
                                    .rounded_full()
                                    .bg(pal.accent),
                            ),
                    ),
            )
            .child(
                div()
                    .w(px(38.))
                    .text_right()
                    .text_size(px(12.))
                    .child(format!("{level}%")),
            )
    }

    fn next_button(&self, side: f32, cx: &Context<Self>) -> impl IntoElement {
        div()
            .id("next-screen")
            .aria_label(self.next_label.clone())
            .size(px(side))
            .rounded_full()
            .bg(rgb(0x25262c))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.refresh_frame(true, cx);
                cx.notify();
            }))
            .child(
                canvas(
                    |_, _, _| {},
                    |b, _, window, _| {
                        let mut path = PathBuilder::stroke(px(2.));
                        for (left, y, dir) in [(9., 14., 1.), (27., 22., -1.)] {
                            let p = |x: f32, dy: f32| {
                                b.center() + point(px(left + x * dir - 18.), px(y + dy - 18.))
                            };
                            path.move_to(p(18., 0.));
                            path.line_to(p(0., 0.));
                            path.move_to(p(5., -5.));
                            path.line_to(p(0., 0.));
                            path.line_to(p(5., 5.));
                        }
                        if let Ok(path) = path.build() {
                            window.paint_path(path, rgb(0xffffff));
                        }
                    },
                )
                .size_full(),
            )
    }

    fn pip_controls(
        &self,
        app: &SeikaApp,
        sender: &str,
        compact: bool,
        pal: Palette,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let local = sender == "local";
        let stream_available = !local || app.call_snapshot.screen_audio_enabled;
        let mic = app.call_snapshot.mic_enabled;
        let voice = app.audio.call_volume_percent;
        let stream = app.stream_volumes.get(sender);
        let tint = |muted| if muted { rgb(0xffa4ac) } else { rgb(0xffffff) };
        let multiple = self.sources.len() > 1;
        let side = if compact || multiple { 32. } else { 37. };
        let button = |id: &'static str, label| {
            div()
                .id(id)
                .aria_label(app.i18n.t(label).to_owned())
                .size(px(side))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |d| {
                    d.bg(if id == "pip-stop" {
                        rgba(0xb72d43ff)
                    } else {
                        rgba(0xffffff32)
                    })
                })
        };
        let stop_label = if local || app.in_direct_call() {
            122
        } else {
            460
        };
        let row = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded_full()
            .p(px(if compact { 3. } else { 5. }))
            .bg(rgba(0x191c20c2))
            .when(multiple, |row| row.child(self.next_button(side, cx)))
            .child(
                button("pip-mic", if mic { 465 } else { 466 })
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.update_call(cx, |app, _| app.toggle_mic());
                    }))
                    .child(render_mic_icon(!mic, tint(!mic))),
            )
            .child(
                button("pip-voice", if voice == 0 { 462 } else { 461 })
                    .on_hover(cx.listener(|view, inside: &bool, _, cx| {
                        if *inside {
                            view.show_volume(Some(Volume::Voice), cx);
                        }
                    }))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.update_call(cx, |app, _| {
                            let level = toggle_level(
                                app.audio.call_volume_percent,
                                &mut app.phone.voice_before_mute,
                            );
                            app.apply_call_volume(level);
                        });
                    }))
                    .child(render_speaker_icon(voice == 0, tint(voice == 0))),
            )
            .child(
                button("pip-stream", if stream == 0 { 464 } else { 463 })
                    .when(!stream_available, |d| d.opacity(0.45).cursor_default())
                    .when(stream_available, |d| {
                        d.on_hover(cx.listener(|view, inside: &bool, _, cx| {
                            if *inside {
                                view.show_volume(Some(Volume::Stream), cx);
                            }
                        }))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.update_call(cx, |app, target| {
                                let mut saved = app.phone.streams_before_mute.remove(target);
                                let level =
                                    toggle_level(app.stream_volumes.get(target), &mut saved);
                                if let Some(level) = saved {
                                    app.phone
                                        .streams_before_mute
                                        .insert(target.to_owned(), level);
                                }
                                app.stream_volumes.set(target, level);
                            });
                        }))
                    })
                    .child(render_monitor_icon(
                        tint(stream == 0),
                        Some(!stream_available || stream == 0),
                    )),
            )
            .child(
                button("pip-stop", stop_label)
                    .relative()
                    .bg(rgb(0xcf3e50))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.update_call(cx, |app, sender| {
                            if sender == "local" {
                                app.stop_screen_sharing_now();
                            } else {
                                app.stop_or_hide_remote_screen(sender.to_owned());
                            }
                        });
                    }))
                    .child(render_monitor_icon(rgb(0xffffff), None))
                    .child(render_stop_ring(rgb(0xffffff), 0.)),
            );
        div()
            .id("pip-tools")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .items_center()
            .gap(px(if compact { 3. } else { 5. }))
            .on_hover(cx.listener(|view, inside: &bool, _, cx| {
                if !inside {
                    view.show_volume(None, cx);
                }
            }))
            .when_some(
                self.volume
                    .visible()
                    .filter(|v| *v == Volume::Voice || stream_available),
                |d, channel| {
                    let (level, label) = match channel {
                        Volume::Voice => (voice, 401),
                        Volume::Stream => (stream, 402),
                    };
                    d.child(self.slider(channel, level, app.i18n.t(label).into(), compact, pal, cx))
                },
            )
            .child(row)
            .into_any_element()
    }
}

impl Render for PipWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(old) = self.retired.take() {
            let _ = window.drop_image(old);
        }
        let inset = self.frame.prepare(window, cx);
        if let Some((_, _, image)) = &self.current_tile {
            self.geometry.update(window, cx, image.size(0), inset);
        }
        if window.is_window_hovered() {
            self.frame.pip_controls.show(());
        } else {
            self.finish_drag(cx);
            self.volume.close();
            self.frame.pip_controls.close();
        }
        let Some(owner) = self.owner.upgrade() else {
            window.remove_window();
            return div();
        };
        let app = owner.read(cx);
        if app.phone.connection != Some(self.connection) {
            window.remove_window();
            return div();
        }
        let mut pal = app.resolve_palette(app.last_system_dark);
        pal.window_radius = titlebar::window_radius(window);
        let compact = titlebar::compact_pip(window);
        let controls = self
            .sender()
            .filter(|_| self.frame.pip_controls.visible().is_some())
            .map(|sender| self.pip_controls(app, sender, compact, pal, cx));
        let content = div()
            .id("pip-content")
            .relative()
            .size_full()
            .overflow_hidden()
            .rounded(px(pal.window_radius))
            .bg(rgb(0x0d0e11))
            .on_mouse_move(cx.listener(|view, ev: &gpui::MouseMoveEvent, _, cx| {
                if view.dragging {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        view.adjust(ev.position.x, cx);
                    } else {
                        view.finish_drag(cx);
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, ev: &gpui::MouseUpEvent, _, cx| {
                    if view.dragging {
                        view.adjust(ev.position.x, cx);
                        view.finish_drag(cx);
                    }
                }),
            )
            .when_some(self.current_tile.as_ref(), |el, (_, _, image)| {
                el.child(
                    img(image.clone())
                        .rounded(px(pal.window_radius))
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
            })
            .when_some(controls, |el, buttons| {
                el.child(
                    div()
                        .absolute()
                        .bottom(
                            px(if compact { 5. } else { 12. }) - self.frame.pip_controls.shift(),
                        )
                        .map(|bar| self.frame.pip_controls.paint(bar))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(buttons),
                )
            });
        self.frame.wrap(
            div()
                .size_full()
                .font_family("Inter")
                .track_focus(&self.focus)
                .on_key_down(|ev, window, cx| {
                    if ev.keystroke.key == "escape" && window.is_fullscreen() {
                        window.toggle_fullscreen();
                        cx.stop_propagation();
                    }
                }),
            content,
            app,
            pal,
            window,
        )
    }
}

fn configured_size(config: &seika_core::config::AppConfig) -> Size<Pixels> {
    size(px(config.pip_width as f32), px(config.pip_height as f32))
}

fn minimum() -> Size<Pixels> {
    size(
        px(Metric::PipWidth.spec().2 as f32),
        px(Metric::PipHeight.spec().2 as f32),
    )
}

fn limits(display: Option<Bounds<Pixels>>, border: Pixels) -> Size<Pixels> {
    let max = size(
        px(Metric::PipWidth.spec().3 as f32),
        px(Metric::PipHeight.spec().3 as f32),
    );
    display.map_or(max, |b| {
        size(
            max.width.min(b.size.width - border),
            max.height.min(b.size.height - border),
        )
    })
}

fn aspect(video: Size<gpui::DevicePixels>) -> f32 {
    video.width.0.max(1) as f32 / video.height.0.max(1) as f32
}

fn proportional(width: Pixels, ratio: f32, limit: Size<Pixels>) -> Size<Pixels> {
    let min = minimum();
    let width = width
        .max(min.width)
        .max(min.height * ratio)
        .min(limit.width)
        .min(limit.height * ratio)
        .max(px(1.));
    // Round the long edge first so portrait windows do not lose a pixel on each reopen.
    if ratio < 1. {
        let height = (width / ratio).round();
        size((height * ratio).round(), height)
    } else {
        let width = width.round();
        size(width, (width / ratio).round().max(px(1.)))
    }
}

fn fit_video(mut preferred: Size<Pixels>, ratio: f32, limit: Size<Pixels>) -> Size<Pixels> {
    if (preferred.width < preferred.height) != (ratio < 1.) {
        std::mem::swap(&mut preferred.width, &mut preferred.height);
    }
    let width = if ratio < 1. && (preferred.height * ratio - preferred.width).abs() <= px(0.5) {
        preferred.height * ratio
    } else if (preferred.width / ratio - preferred.height).abs() <= px(0.5) {
        preferred.width
    } else {
        preferred.width.min(preferred.height * ratio)
    };
    proportional(width, ratio, limit)
}

fn resized_video(offered: Size<Pixels>, ratio: f32, limit: Size<Pixels>) -> Size<Pixels> {
    let height = (offered.width * ratio + offered.height) / (ratio * ratio + 1.);
    proportional(height * ratio, ratio, limit)
}

fn same_size(a: Size<Pixels>, b: Size<Pixels>) -> bool {
    // Integer window coordinates can round the constrained dimension in either direction.
    (a.width - b.width).abs() <= px(1.) && (a.height - b.height).abs() <= px(1.)
}

// Keep the windowed video size independent of shadows, fullscreen and transient display bounds.
struct Geometry {
    preferred: Size<Pixels>,
    normal: Size<Pixels>,
    last: Option<Size<Pixels>>,
    ratio: f32,
    inset: Pixels,
    pending: Option<(Instant, Size<Pixels>)>,
}

impl Geometry {
    fn new(preferred: Size<Pixels>) -> Self {
        Self {
            preferred,
            normal: preferred,
            last: None,
            ratio: 0.,
            inset: px(0.),
            pending: None,
        }
    }

    fn update(
        &mut self,
        window: &mut Window,
        cx: &gpui::App,
        video: Size<gpui::DevicePixels>,
        inset: Pixels,
    ) {
        if window.is_fullscreen()
            || window.is_maximized()
            || titlebar::client_frame(window)
                .is_some_and(|t| t.left || t.right || t.top || t.bottom)
        {
            self.last = None;
            return;
        }
        let ratio = aspect(video);
        let border = inset * 2.;
        let viewport = window.viewport_size();
        let content = size(viewport.width - border, viewport.height - border);
        let changed = self.ratio != ratio || self.inset != inset;
        if !changed && self.last == Some(content) {
            return;
        }
        let max = limits(window.display(cx).map(|d| d.visible_bounds()), border);
        if changed || self.last.is_none() {
            self.inset = inset;
            self.ratio = ratio;
            if let Err(error) = set_x11_aspect(window, video, inset) {
                tracing::warn!(%error, "Cannot set the PiP aspect ratio");
            }
            self.normal = fit_video(self.preferred, ratio, max);
        } else if !same_size(content, self.normal) {
            let target = resized_video(content, ratio, max);
            if target != self.normal {
                self.normal = target;
                if target.width >= minimum().width && target.height >= minimum().height {
                    self.preferred = target;
                    self.pending = Some((Instant::now(), target));
                }
            }
        }
        self.last = Some(content);
        if !same_size(self.normal, content) {
            window.resize(size(
                self.normal.width + border,
                self.normal.height + border,
            ));
        }
    }
}

fn placement(
    display: Bounds<Pixels>,
    config: &seika_core::config::AppConfig,
    client: bool,
    content: Size<Pixels>,
) -> Bounds<Pixels> {
    let outer = titlebar::panel_size(content, client);
    let w = outer.width.min(display.size.width);
    let h = outer.height.min(display.size.height);
    let x = if config.pip_corner % 2 == 1 {
        px(0.)
    } else {
        display.size.width - w
    };
    let y = if config.pip_corner >= 2 {
        px(0.)
    } else {
        display.size.height - h
    };
    Bounds::new(display.origin + point(x, y), size(w, h))
}

// X11 window managers also resize from their own borders and keyboard shortcuts.
fn set_x11_aspect(
    window: &Window,
    video: Size<gpui::DevicePixels>,
    inset: Pixels,
) -> Result<(), Box<dyn std::error::Error>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::properties::{AspectRatio, WmSizeHints};
    let RawWindowHandle::Xcb(handle) = HasWindowHandle::window_handle(window)?.as_raw() else {
        return Ok(());
    };
    let id = handle.window.get();
    let (conn, _) = x11rb::connect(None)?;
    let border = (2. * f32::from(inset) * window.scale_factor()).round() as i32;
    let ratio = AspectRatio::new(video.width.0, video.height.0);
    let mut hints = WmSizeHints::get_normal_hints(&conn, id)?
        .reply()?
        .unwrap_or_default();
    hints.base_size = Some((border, border));
    hints.aspect = Some((ratio, ratio));
    hints.set_normal_hints(&conn, id)?.check()?;
    Ok(())
}

pub(crate) fn open_pip_window(
    app: &SeikaApp,
    connection: Uuid,
    close_requested: Arc<AtomicBool>,
    display: Option<Bounds<Pixels>>,
    cx: &mut Context<SeikaApp>,
) {
    let open_flag = app.pip_open.clone();
    let config = &app.config;
    let next_label = app.i18n.t(146).to_owned();
    if open_flag.swap(true, Ordering::Relaxed) {
        return;
    }
    close_requested.store(false, Ordering::Relaxed);
    let flag = open_flag.clone();
    let display = display.or_else(|| cx.primary_display().map(|d| d.visible_bounds()));
    let initial = configured_size(config);
    let content = app
        .video_tiles
        .values()
        .filter(|t| t.is_screen)
        .min_by_key(|t| (t.id.starts_with("local:"), &t.id))
        .map(|tile| {
            let video = tile.image.size(0);
            let border = titlebar::panel_size(Size::default(), app.frame.client).width;
            fit_video(initial, aspect(video), limits(display, border))
        })
        .unwrap_or(initial);
    let bounds = display
        .map(|b| placement(b, config, app.frame.client, content))
        .unwrap_or_else(|| {
            Bounds::centered(None, titlebar::panel_size(content, app.frame.client), cx)
        });
    let frame = titlebar::WindowFrame::new(titlebar::FrameStyle::Pip);
    let owner = cx.weak_entity();
    let opening = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            is_resizable: true,
            window_min_size: Some(minimum()),
            focus: false,
            ..frame.options()
        },
        move |window, cx| {
            cx.new(|cx| {
                if let Some(app) = owner.upgrade() {
                    cx.observe(&app, |_, _, cx| cx.notify()).detach();
                }
                let mut view = PipWindowView {
                    frame,
                    focus: cx.focus_handle(),
                    geometry: Geometry::new(initial),
                    owner,
                    connection,
                    open_flag,
                    next_label,
                    sources: vec![],
                    current_tile: None,
                    retired: None,
                    dragging: false,
                    volume: Menu::default(),
                    rail_left: Default::default(),
                };
                view.start(close_requested, window, cx);
                view
            })
        },
    );
    cx.spawn(async move |this, cx| {
        if opening.await.is_err() {
            flag.store(false, Ordering::Relaxed);
            let _ = this.update(cx, |app, cx| {
                app.error_banner = Some(format!("[SEIKA-DESK-4007] {}", app.i18n.t(152)));
                cx.notify();
            });
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slider_endpoints_and_drags_past_the_rail_are_clamped() {
        for (x, level) in [
            (-8., 0),
            (0., 0),
            (RAIL / 2., 100),
            (RAIL, 200),
            (RAIL + 10., 200),
        ] {
            assert_eq!(percent_at(px(x)), level);
        }
    }

    #[test]
    fn mute_restores_the_original_level() {
        let mut saved = None;
        assert_eq!(toggle_level(168, &mut saved), 0);
        assert_eq!(toggle_level(0, &mut saved), 168);
        assert_eq!(toggle_level(0, &mut saved), 100);
    }

    #[test]
    fn windowed_video_follows_the_source_without_changing_the_preference() {
        let preferred = size(px(640.), px(360.));
        let max = size(px(1280.), px(720.));
        assert_eq!(fit_video(preferred, 16. / 9., max), preferred);
        assert_eq!(fit_video(preferred, 4. / 3., max), size(px(480.), px(360.)));
        assert_eq!(
            fit_video(preferred, 9. / 16., max),
            size(px(360.), px(640.))
        );
        assert_eq!(fit_video(preferred, 1., max), size(px(360.), px(360.)));
        assert_eq!(
            fit_video(preferred, 16. / 9., size(px(500.), px(225.))),
            size(px(400.), px(225.))
        );
    }

    #[test]
    fn corner_drag_tracks_both_axes_and_round_trips_without_shrinking() {
        let max = limits(None, px(0.));
        for ratio in [16. / 9., 9. / 16., 4. / 3., 21. / 9.] {
            let previous = fit_video(size(px(640.), px(360.)), ratio, max);
            for (dx, dy) in [(100., 0.), (0., 120.), (140., 30.), (-110., -40.)] {
                let offered = size(previous.width + px(dx), previous.height + px(dy));
                let target = resized_video(offered, ratio, max);
                assert_eq!(target.width > previous.width, dx + dy > 0.);
                assert!((target.width / ratio - target.height).abs() <= px(1.));
                assert_eq!(fit_video(target, ratio, max), target);
            }
        }
    }

    #[test]
    fn limits_include_the_shadow_once_and_leave_room_for_pip_controls() {
        let small = size(px(1.), px(2.));
        let max = limits(None, px(0.));
        let min = minimum();
        for ratio in [16. / 9., 9. / 16., 4. / 3.] {
            let target = resized_video(small, ratio, max);
            assert!(target.width >= min.width && target.height >= min.height);
        }
        let display = Bounds::new(point(px(-750.), px(0.)), size(px(676.), px(396.)));
        let limit = limits(Some(display), px(36.));
        assert_eq!(
            resized_video(max, 16. / 9., limit),
            size(px(640.), px(360.))
        );
    }

    #[test]
    fn corners_use_display_origin_and_fit_small_monitors() {
        let mut cfg = seika_core::config::AppConfig::default();
        let display = Bounds::new(point(px(-1000.), px(10.)), size(px(1000.), px(750.)));
        for (i, (x, y)) in [(-640., 400.), (-1000., 400.), (-640., 10.), (-1000., 10.)]
            .into_iter()
            .enumerate()
        {
            cfg.pip_corner = i as u8;
            assert_eq!(
                placement(display, &cfg, false, configured_size(&cfg)).origin,
                point(px(x), px(y))
            );
        }
        cfg.pip_corner = 0;
        let pip = placement(display, &cfg, true, configured_size(&cfg));
        assert_eq!(pip.right(), display.right());
        assert_eq!(pip.bottom(), display.bottom());
        assert_eq!(pip.size, size(px(676.), px(396.)));
        cfg.pip_width = 4000;
        cfg.pip_height = 3000;
        assert_eq!(
            placement(display, &cfg, false, configured_size(&cfg)),
            display
        );
        assert_eq!(
            placement(display, &cfg, true, configured_size(&cfg)),
            display
        );
    }
}
