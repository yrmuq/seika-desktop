use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Bounds, Context, IntoElement, ObjectFit, ParentElement, Render, RenderImage,
    Styled, StyledImage, TitlebarOptions, Window, WindowBounds, WindowOptions, div, img, px, rgb,
    size,
};
use image::{Frame, RgbaImage};
use seika_media::rtc::SharedVideoFrames;
use smallvec::smallvec;

use crate::APP_ICON_PNG;

pub(crate) struct PipWindowView {
    frames: SharedVideoFrames,
    open_flag: Arc<AtomicBool>,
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        open_flag.store(true, Ordering::Relaxed);
        close_requested.store(false, Ordering::Relaxed);

        let mut view = Self {
            frames,
            open_flag,
            current_tile: None,
        };
        view.refresh_frame();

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
                    if view.refresh_frame() {
                        cx.notify();
                    }
                });
                if keep_going.is_err() {
                    break;
                }
            }
        })
        .detach();

        view
    }

    fn refresh_frame(&mut self) -> bool {
        let selected = self.frames.lock().ok().and_then(|map| {
            // Prefer remote screen share over local preview; fall back to local screen preview.
            let remote_screen = map
                .values()
                .find(|f| f.is_screen && !f.id.starts_with("local:"));
            let local_screen = map.values().find(|f| f.is_screen);
            remote_screen.or(local_screen).cloned()
        });

        let Some(frame) = selected else {
            if self.current_tile.is_some() {
                self.current_tile = None;
                return true;
            }
            return false;
        };

        if let Some((ref cur_id, cur_seq, _)) = self.current_tile
            && cur_id == &frame.id
            && cur_seq == frame.seq
        {
            return false;
        }

        let Some(rgba) = RgbaImage::from_raw(frame.width, frame.height, frame.bgra) else {
            return false;
        };
        let render_img = Arc::new(RenderImage::new(smallvec![Frame::new(rgba)]));
        self.current_tile = Some((frame.id, frame.seq, render_img));
        true
    }
}

impl Render for PipWindowView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0x0d0e11))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .when_some(self.current_tile.as_ref(), |el, (_, _, image)| {
                el.child(
                    img(image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
            })
            .when(self.current_tile.is_none(), |el| {
                el.child(div().text_sm().text_color(rgb(0x8c9099)).child("Seika PiP"))
            })
    }
}

/// Opens a dedicated GPUI PiP window with a separate title (`Seika PiP`) and Wayland `app_id`
/// (`io.github.yrmuq.Seika.PiP`) so KDE Window Rules can target it independently.
pub(crate) fn open_pip_window(
    frames: SharedVideoFrames,
    open_flag: Arc<AtomicBool>,
    close_requested: Arc<AtomicBool>,
    cx: &mut App,
) {
    if open_flag.load(Ordering::Relaxed) {
        return;
    }
    let bounds = Bounds::centered(None, size(px(640.0), px(360.0)), cx);
    let icon = image::load_from_memory_with_format(APP_ICON_PNG, image::ImageFormat::Png)
        .ok()
        .map(|img| Arc::new(img.to_rgba8()));

    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Seika PiP".into()),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            icon,
            app_id: Some("io.github.yrmuq.Seika.PiP".to_string()),
            ..Default::default()
        },
        move |window, cx| {
            cx.new(|cx| PipWindowView::new(frames, open_flag, close_requested, window, cx))
        },
    )
    .detach();
}
