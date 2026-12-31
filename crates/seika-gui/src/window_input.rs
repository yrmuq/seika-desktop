use gpui::{Bounds, Pixels, Window, point, px, size};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::{Cell, OnceCell};
use x11rb::{
    connection::Connection,
    protocol::{
        shape::{self, SK, SO},
        xproto::{ClipOrdering, Rectangle},
    },
    rust_connection::RustConnection,
};

#[derive(Default)]
pub(crate) struct WindowInput {
    last: Cell<Option<Outline>>,
    x11: OnceCell<Option<Box<RustConnection>>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Outline {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    radius: i32,
}

impl Outline {
    fn new(frame: Bounds<Pixels>, radius: Pixels, outset: Pixels, scale: f32) -> Option<Self> {
        let frame = frame.dilate(outset);
        let units = |p: Pixels| (f32::from(p) * scale).round() as i32;
        let (left, top) = (units(frame.left()), units(frame.top()));
        let (right, bottom) = (units(frame.right()), units(frame.bottom()));
        let short = (right - left).min(bottom - top);
        (short > 0).then(|| Self {
            left,
            top,
            right,
            bottom,
            radius: units(radius + outset).clamp(0, short / 2),
        })
    }

    // Both protocols accept a union of rectangles. Sample each curved row at pixel centers.
    fn rectangles(self) -> Vec<Rectangle> {
        let mut rows = Vec::with_capacity((2 * self.radius + 1) as usize);
        let mut push = |y, trim, height| {
            rows.push(Rectangle {
                x: (self.left + trim) as i16,
                y: y as i16,
                width: (self.right - self.left - 2 * trim) as u16,
                height: height as u16,
            });
        };
        let r = self.radius as f64;
        for i in 0..self.radius {
            let dy = r - i as f64 - 0.5;
            let trim = (r - (r * r - dy * dy).sqrt()).round() as i32;
            push(self.top + i, trim, 1);
            push(self.bottom - 1 - i, trim, 1);
        }
        let center = self.bottom - self.top - 2 * self.radius;
        if center > 0 {
            push(self.top + self.radius, 0, center);
        }
        rows
    }
}

impl WindowInput {
    pub(crate) fn fit(
        &self,
        window: &Window,
        frame: Bounds<Pixels>,
        radius: Pixels,
        outset: Pixels,
    ) {
        self.update(window, Some((frame, radius, outset)));
    }

    pub(crate) fn reset(&self, window: &Window) {
        if self.last.get().is_some() {
            self.update(window, None);
        }
    }

    fn update(&self, window: &Window, frame: Option<(Bounds<Pixels>, Pixels, Pixels)>) {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        // Wayland uses surface coordinates, X11 uses physical pixels.
        let x11 = match handle.as_raw() {
            RawWindowHandle::Xcb(h) => Some(h.window.get()),
            RawWindowHandle::Wayland(_) => None,
            _ => return,
        };
        let scale = if x11.is_some() {
            window.scale_factor()
        } else {
            1.
        };
        let outline =
            frame.and_then(|(bounds, radius, outset)| Outline::new(bounds, radius, outset, scale));
        if self.last.get() == outline {
            return;
        }
        let rects = outline.map(Outline::rectangles);
        if let Some(id) = x11 {
            if let Err(error) = self.set_x11(id, rects.as_deref()) {
                tracing::warn!(%error, "Cannot set the X11 window input region");
                return;
            }
        } else {
            let region = rects.map(|rects| {
                rects
                    .into_iter()
                    .map(|r| {
                        Bounds::new(
                            point(px(r.x as f32), px(r.y as f32)),
                            size(px(r.width as f32), px(r.height as f32)),
                        )
                    })
                    .collect::<Vec<_>>()
            });
            window.set_input_region(region.as_deref());
        }
        self.last.set(outline);
    }

    fn set_x11(
        &self,
        id: u32,
        rects: Option<&[Rectangle]>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let Some(conn) = self
            .x11
            .get_or_init(|| {
                Self::connect_x11()
                    .map(Box::new)
                    .map_err(|error| {
                        tracing::warn!(%error, "X11 input shaping unavailable");
                    })
                    .ok()
            })
            .as_deref()
        else {
            return Ok(());
        };
        let request = match rects {
            Some(rows) => shape::rectangles(
                conn,
                SO::SET,
                SK::INPUT,
                ClipOrdering::UNSORTED,
                id,
                0,
                0,
                rows,
            )?,
            None => shape::mask(conn, SO::SET, SK::INPUT, id, 0, 0, x11rb::NONE)?,
        };
        // Check the initial shape and resets, but never wait on each frame of a resize.
        if self.last.get().is_none() || rects.is_none() {
            request.check()?;
        } else {
            request.ignore_error();
            conn.flush()?;
        }
        Ok(())
    }

    fn connect_x11() -> Result<RustConnection, Box<dyn std::error::Error>> {
        let (conn, _) = x11rb::connect(None)?;
        let version = shape::query_version(&conn)?.reply()?;
        if (version.major_version, version.minor_version) < (1, 1) {
            return Err("SHAPE 1.1 is required for input regions".into());
        }
        Ok(conn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains(rows: &[Rectangle], x: i32, y: i32) -> bool {
        rows.iter().any(|r| {
            (0..i32::from(r.width)).contains(&(x - i32::from(r.x)))
                && (0..i32::from(r.height)).contains(&(y - i32::from(r.y)))
        })
    }

    #[test]
    fn fixed_windows_pass_clicks_through_shadows_and_rounded_corners() {
        for (inset, radius, w, h) in [
            (18., 16., 288., 104.), // Call
            (18., 16., 480., 270.), // PiP
            (16., 20., 960., 654.), // Settings
            (16., 20., 468., 540.), // Add account
        ] {
            let frame = Bounds::new(point(px(inset), px(inset)), size(px(w), px(h)));
            for scale in [1., 1.25, 1.5, 2.] {
                let area = Outline::new(frame, px(radius), px(0.), scale).unwrap();
                let rows = area.rectangles();
                let x = (area.left + area.right) / 2;
                let y = (area.top + area.bottom) / 2;
                assert!(contains(&rows, x, y));
                for (edge, outside) in [(area.left, area.left - 1), (area.right - 1, area.right)] {
                    assert!(contains(&rows, edge, y));
                    assert!(!contains(&rows, outside, y));
                    assert!(!contains(&rows, edge, area.top));
                    assert!(!contains(&rows, edge, area.bottom - 1));
                }
                assert!(contains(&rows, x, area.top));
                assert!(contains(&rows, x, area.bottom - 1));
                assert!(!contains(&rows, x, area.top - 1));
                assert!(!contains(&rows, x, area.bottom));
            }
        }
    }

    #[test]
    fn main_keeps_only_the_resize_band_outside_the_frame() {
        let frame = Bounds::new(point(px(18.), px(18.)), size(px(920.), px(450.)));
        for scale in [1., 1.25, 1.5, 2.] {
            let rows = Outline::new(frame, px(16.), px(4.), scale)
                .unwrap()
                .rectangles();
            let hit = |x: f32, y: f32| contains(&rows, (x * scale) as i32, (y * scale) as i32);
            assert!(hit(15., 80.) && hit(940., 80.) && hit(240., 16.) && hit(240., 470.));
            assert!(!hit(13., 80.) && !hit(943., 80.) && !hit(240., 13.) && !hit(240., 473.));
            assert!(hit(21., 21.));
            assert!(!hit(15., 15.));
        }
    }

    #[test]
    fn input_tracks_actual_animated_and_resized_bounds() {
        let region = |x, y, w, h| {
            Outline::new(
                Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
                px(20.),
                px(0.),
                1.,
            )
        };
        assert!(region(0., 0., 0., 0.).is_none());
        let opening = region(44., 48., 412., 476.).unwrap().rectangles();
        let open = region(16., 16., 468., 540.).unwrap().rectangles();
        assert!(!contains(&opening, 22, 200));
        assert!(contains(&open, 22, 200));
        let tiny = region(16., 16., 8., 4.).unwrap().rectangles();
        assert!(contains(&tiny, 20, 17));
        assert!(!contains(&tiny, 22, 20));
    }
}
