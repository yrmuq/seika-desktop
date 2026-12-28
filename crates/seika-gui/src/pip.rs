use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::app::SeikaApp;
use crate::workspace::{
    render_mic_icon, render_monitor_icon, render_speaker_icon, render_stop_ring,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AppContext, Bounds, Context, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    PathBuilder, Pixels, Render, RenderImage, StatefulInteractiveElement, Styled, StyledImage,
    TitlebarOptions, Window, WindowBounds, WindowOptions, canvas, div, img, point, px, rgb, size,
};
use gpui::{WeakEntity, rgba};
use uuid::Uuid;

use crate::APP_ICON_PNG;

pub(crate) struct PipWindowView {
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
    fn new(
        owner: WeakEntity<SeikaApp>,
        connection: Uuid,
        open_flag: Arc<AtomicBool>,
        close_requested: Arc<AtomicBool>,
        next_label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            owner,
            connection,
            open_flag,
            current_tile: None,
            sources: vec![],
            next_label,
            retired: None,
        };
        view.refresh_frame(false, cx);

        cx.spawn_in(window, async move |this, cx| {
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
                let keep_going = this.update(cx, |view, cx| {
                    if view.refresh_frame(false, cx) {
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

        view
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
        if self.retired.is_none() {
            self.retired = self.current_tile.take().map(|t| t.2);
        }
        self.current_tile = Some((frame.id.clone(), frame.seq, frame.image.clone()));
        true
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

impl SeikaApp {
    fn pip_controls(&self, sender: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let local = sender == "local";
        let stream_available = !local || self.call_snapshot.screen_audio_enabled;
        let mic = self.call_snapshot.mic_enabled;
        let voice = self.audio.call_volume_percent;
        let stream = self.stream_volumes.get(sender);
        let tint = |muted| if muted { rgb(0xffa4ac) } else { rgb(0xffffff) };
        let button = |id: &'static str, label| {
            div()
                .id(id)
                .aria_label(self.i18n.t(label).to_owned())
                .size(px(35.))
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
        let target = sender.to_owned();
        let stop = sender.to_owned();
        let stop_label = if local || self.in_direct_call() {
            122
        } else {
            460
        };
        div()
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded_full()
            .p(px(5.))
            .border_1()
            .border_color(rgba(0xffffff32))
            .bg(rgba(0x15161be0))
            .child(
                button("pip-mic", if mic { 465 } else { 466 })
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.toggle_mic();
                        cx.notify();
                    }))
                    .child(render_mic_icon(!mic, tint(!mic))),
            )
            .child(
                button("pip-voice", if voice == 0 { 462 } else { 461 })
                    .on_click(cx.listener(|app, _, _, cx| {
                        let level = toggle_level(
                            app.audio.call_volume_percent,
                            &mut app.phone.voice_before_mute,
                        );
                        app.apply_call_volume(level);
                        cx.notify();
                    }))
                    .child(render_speaker_icon(voice == 0, tint(voice == 0))),
            )
            .child(
                button("pip-stream", if stream == 0 { 464 } else { 463 })
                    .when(!stream_available, |d| d.opacity(0.45).cursor_default())
                    .when(stream_available, |d| {
                        d.on_click(cx.listener(move |app, _, _, cx| {
                            let mut saved = app.phone.streams_before_mute.remove(&target);
                            let level = toggle_level(app.stream_volumes.get(&target), &mut saved);
                            if let Some(level) = saved {
                                app.phone.streams_before_mute.insert(target.clone(), level);
                            }
                            app.stream_volumes.set(&target, level);
                            cx.notify();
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
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if local {
                            app.stop_screen_sharing_now();
                        } else {
                            app.stop_or_hide_remote_screen(stop.clone());
                        }
                        cx.notify();
                    }))
                    .child(render_monitor_icon(rgb(0xffffff), None))
                    .child(render_stop_ring(0.)),
            )
            .into_any_element()
    }
}

impl Render for PipWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(old) = self.retired.take() {
            let _ = window.drop_image(old);
        }
        let controls = if window.is_window_hovered() {
            self.current_tile.as_ref().and_then(|(id, _, _)| {
                let sender = id.strip_suffix(":screen")?;
                self.owner
                    .update(cx, |app, cx| {
                        (app.phone.connection == Some(self.connection))
                            .then(|| app.pip_controls(sender, cx))
                    })
                    .ok()
                    .flatten()
            })
        } else {
            None
        };
        div()
            .id("pip-content")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(0x0d0e11))
            .when_some(self.current_tile.as_ref(), |el, (_, _, image)| {
                el.child(
                    img(image.clone())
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
                        .bottom(px(9.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(buttons),
                )
            })
            .when(self.sources.len() > 1, |el| {
                el.child(
                    div()
                        .id("next-screen")
                        .aria_label(self.next_label.clone())
                        .absolute()
                        .top(px(10.))
                        .right(px(12.))
                        .size(px(36.))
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
                                            b.origin + point(px(left + x * dir), px(y + dy))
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
                        ),
                )
            })
    }
}

fn placement(display: Bounds<Pixels>, config: &seika_core::config::AppConfig) -> Bounds<Pixels> {
    let w = px(config.pip_width as f32).min(display.size.width);
    let h = px(config.pip_height as f32).min(display.size.height);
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

/// Opens a dedicated GPUI PiP window with a separate title (`Seika PiP`) and Wayland `app_id`
/// (`io.github.yrmuq.Seika.PiP`) so KDE Window Rules can target it independently.
pub(crate) fn open_pip_window(
    connection: Uuid,
    open_flag: Arc<AtomicBool>,
    close_requested: Arc<AtomicBool>,
    config: &seika_core::config::AppConfig,
    display: Option<Bounds<Pixels>>,
    next_label: String,
    cx: &mut Context<crate::app::SeikaApp>,
) {
    if open_flag.swap(true, Ordering::Relaxed) {
        return;
    }
    close_requested.store(false, Ordering::Relaxed);
    let flag = open_flag.clone();
    let bounds = display
        .or_else(|| cx.primary_display().map(|d| d.visible_bounds()))
        .map(|b| placement(b, config))
        .unwrap_or_else(|| {
            Bounds::centered(
                None,
                size(px(config.pip_width as f32), px(config.pip_height as f32)),
                cx,
            )
        });
    let icon = image::load_from_memory_with_format(APP_ICON_PNG, image::ImageFormat::Png)
        .ok()
        .map(|img| Arc::new(img.to_rgba8()));

    let owner = cx.weak_entity();
    let opening = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(format!("{} PiP", seika_core::APP_NAME).into()),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            icon,
            focus: false,
            app_id: Some(format!("{}.PiP", seika_core::APP_ID)),
            ..Default::default()
        },
        move |window, cx| {
            cx.new(|cx| {
                if let Some(app) = owner.upgrade() {
                    cx.observe(&app, |_, _, cx| cx.notify()).detach();
                }
                PipWindowView::new(
                    owner,
                    connection,
                    open_flag,
                    close_requested,
                    next_label,
                    window,
                    cx,
                )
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
    fn mute_restores_the_original_level() {
        let mut saved = None;
        assert_eq!(toggle_level(168, &mut saved), 0);
        assert_eq!(toggle_level(0, &mut saved), 168);
        assert_eq!(toggle_level(0, &mut saved), 100);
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
            assert_eq!(placement(display, &cfg).origin, point(px(x), px(y)));
        }
        cfg.pip_width = 4000;
        cfg.pip_height = 3000;
        assert_eq!(placement(display, &cfg), display);
    }
}
