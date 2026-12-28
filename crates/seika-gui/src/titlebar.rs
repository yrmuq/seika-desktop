use super::*;
use gpui::{
    AppContext, CursorStyle, Decorations, Div, FontWeight, PathBuilder, ResizeEdge, Tiling,
    WindowButton, rgb,
};

const HEIGHT: f32 = 42.;

pub(super) fn window_radius(window: &Window) -> f32 {
    match client_frame(window) {
        Some(t) if !window.is_maximized() && !(t.top || t.left || t.right || t.bottom) => 16.,
        _ => 0.,
    }
}

pub(super) fn client_frame(window: &Window) -> Option<Tiling> {
    // The window manager may insist on drawing its own frame, e.g. on X11 without a compositor.
    match window.window_decorations() {
        Decorations::Client { tiling } if !window.is_fullscreen() => Some(tiling),
        _ => None,
    }
}

pub(super) fn content_size(window: &Window) -> gpui::Size<Pixels> {
    let mut size = window.viewport_size();
    if client_frame(window).is_some() {
        size.height = (size.height - px(HEIGHT)).max(px(0.));
    }
    size
}

impl SeikaApp {
    pub(super) fn titlebar(&self, pal: Palette, window: &Window, cx: &mut Context<Self>) -> Div {
        let controls = window.window_controls();
        let zoom = controls.maximize && window.is_resizable();
        let maximized = window.is_maximized();
        let grip = div()
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .h_full()
            .items_center()
            .pl(px(17.))
            .gap(px(9.))
            .font_family("Manrope")
            .text_size(px(15.))
            .font_weight(FontWeight::BOLD)
            .text_color(pal.text)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, ev: &MouseDownEvent, window, _| {
                    if zoom && ev.click_count == 2 {
                        app.title_drag = None;
                        window.zoom_window();
                    } else {
                        app.title_drag = Some(ev.position);
                    }
                }),
            )
            .when(controls.window_menu, |grip| {
                grip.on_mouse_down(MouseButton::Right, |ev, window, _| {
                    window.show_window_menu(ev.position);
                })
            })
            .when_some(self.app_icon_image.as_ref(), |grip, icon| {
                grip.child(
                    img(icon.clone())
                        .size(px(23.))
                        .object_fit(ObjectFit::Contain),
                )
            })
            .child(seika_core::APP_NAME);
        let button = |action: WindowButton, label| {
            let close = action == WindowButton::Close;
            let name = self.i18n.t(label).to_owned();
            div()
                .id(("window-control", label))
                .aria_label(name.clone())
                .w(px(44.))
                .h(px(32.))
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(px(9.))
                .text_color(pal.muted)
                .hover(move |style| {
                    if close {
                        style.bg(rgb(0xcc394b)).text_color(rgb(0xffffff))
                    } else {
                        style.bg(pal.item_hover).text_color(pal.text)
                    }
                })
                .on_click(move |_, window, _| match action {
                    WindowButton::Minimize => window.minimize_window(),
                    WindowButton::Maximize => window.zoom_window(),
                    WindowButton::Close => window.remove_window(),
                })
                .tooltip(move |_, cx| cx.new(|_| ControlHint(name.clone(), pal)).into())
                .child(control_icon(action, maximized))
        };
        div()
            .flex()
            .w_full()
            .h(px(HEIGHT))
            .flex_shrink_0()
            .items_center()
            .bg(pal.titlebar)
            .rounded_t(px(pal.window_radius))
            .border_b_1()
            .border_color(pal.divider)
            .pr(px(6.))
            .gap(px(2.))
            .child(grip)
            .when(controls.minimize && window.is_minimizable(), |bar| {
                bar.child(button(WindowButton::Minimize, 414))
            })
            .when(zoom, |bar| {
                bar.child(button(
                    WindowButton::Maximize,
                    if maximized { 416 } else { 415 },
                ))
            })
            .child(button(WindowButton::Close, 69))
    }
}

struct ControlHint(String, Palette);

impl Render for ControlHint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded(px(8.))
            .bg(self.1.surface_alt)
            .border_1()
            .border_color(self.1.border)
            .text_color(self.1.text)
            .text_size(px(13.))
            .px(px(10.))
            .py(px(5.))
            .child(self.0.clone())
    }
}

fn control_icon(action: WindowButton, maximized: bool) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let at = |x, y| bounds.origin + point(px(x), px(y));
            let mut path = PathBuilder::stroke(px(1.5));
            match action {
                WindowButton::Minimize => {
                    path.move_to(at(2., 8.));
                    path.line_to(at(14., 8.));
                }
                WindowButton::Maximize => {
                    let top = if maximized {
                        path.move_to(at(5., 5.));
                        path.line_to(at(5., 2.));
                        path.line_to(at(14., 2.));
                        path.line_to(at(14., 11.));
                        path.line_to(at(11., 11.));
                        5.
                    } else {
                        2.
                    };
                    path.move_to(at(2., top));
                    path.line_to(at(16. - top, top));
                    path.line_to(at(16. - top, 14.));
                    path.line_to(at(2., 14.));
                    path.close();
                }
                WindowButton::Close => {
                    path.move_to(at(2.5, 2.5));
                    path.line_to(at(13.5, 13.5));
                    path.move_to(at(13.5, 2.5));
                    path.line_to(at(2.5, 13.5));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, window.text_style().color);
            }
        },
    )
    .size(px(16.))
}

pub(super) fn resize_handles(root: Div, tiled: Tiling) -> Div {
    use CursorStyle::{
        ResizeLeftRight, ResizeUpDown, ResizeUpLeftDownRight, ResizeUpRightDownLeft,
    };
    use ResizeEdge::*;
    let handle = |edge, cursor| {
        div().absolute().occlude().cursor(cursor).on_mouse_down(
            MouseButton::Left,
            move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(edge);
            },
        )
    };
    let strip = px(4.);
    let corner = px(9.);
    root.when(!tiled.left, |d| {
        d.child(
            handle(Left, ResizeLeftRight)
                .left_0()
                .top_0()
                .w(strip)
                .h_full(),
        )
    })
    .when(!tiled.right, |d| {
        d.child(
            handle(Right, ResizeLeftRight)
                .right_0()
                .top_0()
                .w(strip)
                .h_full(),
        )
    })
    .when(!tiled.top, |d| {
        d.child(handle(Top, ResizeUpDown).top_0().left_0().h(strip).w_full())
    })
    .when(!tiled.bottom, |d| {
        d.child(
            handle(Bottom, ResizeUpDown)
                .bottom_0()
                .left_0()
                .h(strip)
                .w_full(),
        )
    })
    .when(!tiled.top && !tiled.left, |d| {
        d.child(
            handle(TopLeft, ResizeUpLeftDownRight)
                .left_0()
                .top_0()
                .size(corner),
        )
    })
    .when(!tiled.top && !tiled.right, |d| {
        d.child(
            handle(TopRight, ResizeUpRightDownLeft)
                .right_0()
                .top_0()
                .size(corner),
        )
    })
    .when(!tiled.bottom && !tiled.left, |d| {
        d.child(
            handle(BottomLeft, ResizeUpRightDownLeft)
                .left_0()
                .bottom_0()
                .size(corner),
        )
    })
    .when(!tiled.bottom && !tiled.right, |d| {
        d.child(
            handle(BottomRight, ResizeUpLeftDownRight)
                .right_0()
                .bottom_0()
                .size(corner),
        )
    })
}
