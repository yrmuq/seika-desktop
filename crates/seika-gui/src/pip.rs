use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    AppContext, Bounds, Context, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    PathBuilder, Pixels, Render, RenderImage, StatefulInteractiveElement, Styled, StyledImage,
    TitlebarOptions, Window, WindowBounds, WindowOptions, canvas, div, img, point, px, rgb, size,
};
use image::{Frame, RgbaImage};
use seika_media::rtc::SharedVideoFrames;
use smallvec::smallvec;

use crate::APP_ICON_PNG;

pub(crate) struct PipWindowView {
    frames: SharedVideoFrames,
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
    pub(crate) fn new(
        frames: SharedVideoFrames,
        open_flag: Arc<AtomicBool>,
        close_requested: Arc<AtomicBool>,
        next_label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            frames,
            open_flag,
            current_tile: None,
            sources: vec![],
            next_label,
            retired: None,
        };
        view.refresh_frame(false);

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
                    if view.refresh_frame(false) {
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

    fn refresh_frame(&mut self, cycle: bool) -> bool {
        let Ok(map) = self.frames.lock() else {
            return false;
        };
        let mut sources: Vec<_> = map
            .values()
            .filter(|f| f.is_screen)
            .map(|f| f.id.clone())
            .collect();
        sources.sort_by(|a, b| {
            a.starts_with("local:")
                .cmp(&b.starts_with("local:"))
                .then(a.cmp(b))
        });
        let changed = sources != self.sources;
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
        let Some(frame) = map.get(id) else {
            return changed;
        };
        if self
            .current_tile
            .as_ref()
            .is_some_and(|(key, seq, _)| key == id && *seq == frame.seq)
        {
            return changed;
        }
        let frame = frame.clone();
        drop(map);
        let Some(rgba) = RgbaImage::from_raw(frame.width, frame.height, frame.bgra) else {
            return false;
        };
        let render_img = Arc::new(RenderImage::new(smallvec![Frame::new(rgba)]));
        if self.retired.is_none() {
            self.retired = self.current_tile.take().map(|t| t.2);
        }
        self.current_tile = Some((frame.id, frame.seq, render_img));
        true
    }
}

impl Render for PipWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(old) = self.retired.take() {
            let _ = window.drop_image(old);
        }
        div()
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
            .when(self.sources.len() > 1, |el| {
                el.child(
                    div()
                        .id("next-screen")
                        .aria_label(self.next_label.clone())
                        .absolute()
                        .bottom(px(12.))
                        .right(px(12.))
                        .size(px(36.))
                        .rounded_full()
                        .bg(rgb(0x25262c))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.refresh_frame(true);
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
    frames: SharedVideoFrames,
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
                PipWindowView::new(frames, open_flag, close_requested, next_label, window, cx)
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
