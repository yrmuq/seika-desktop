use super::*;
use gpui::{
    AppContext, CursorStyle, Decorations, Div, FontWeight, PathBuilder, ResizeEdge, Tiling,
    WindowButton, rgb,
};

const HEIGHT: f32 = 42.;
const MARGIN: f32 = 18.;
const RESIZE_OUTSET: f32 = 4.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameStyle {
    Main,
    Call,
    Pip,
}

pub(crate) struct WindowFrame {
    style: FrameStyle,
    input: Rc<window_input::WindowInput>,
    motion: Rc<RefCell<preferences::PopupMotion>>,
    shown: bool,
    title: SharedString,
    pub(crate) client: bool,
    pub(crate) pip_controls: motion::Menu,
    drag: Rc<std::cell::Cell<Option<Point<Pixels>>>>,
}

pub(crate) fn panel_size(content: gpui::Size<Pixels>, client: bool) -> gpui::Size<Pixels> {
    if client {
        size(
            content.width + px(MARGIN * 2.),
            content.height + px(MARGIN * 2.),
        )
    } else {
        content
    }
}

pub(crate) fn compact_pip(window: &Window) -> bool {
    window.viewport_size().height - inset(window) * 2. < px(150.)
}

pub(crate) fn window_radius(window: &Window) -> f32 {
    match client_frame(window) {
        Some(t) if !window.is_maximized() && !(t.top || t.left || t.right || t.bottom) => 16.,
        _ => 0.,
    }
}

pub(crate) fn client_frame(window: &Window) -> Option<Tiling> {
    // The window manager may insist on drawing its own frame, e.g. on X11 without a compositor.
    match window.window_decorations() {
        Decorations::Client { tiling } if !window.is_fullscreen() => Some(tiling),
        _ => None,
    }
}

pub(super) fn inset(window: &Window) -> Pixels {
    px(if window_radius(window) > 0. {
        MARGIN
    } else {
        0.
    })
}

impl WindowFrame {
    pub(crate) fn new(style: FrameStyle) -> Self {
        // Keep native titles for the task switcher even on borderless video.
        let name = seika_core::APP_NAME;
        let title = match style {
            FrameStyle::Main => SharedString::from(name),
            FrameStyle::Call => format!("{name} Call").into(),
            FrameStyle::Pip => format!("{name} PiP").into(),
        };
        Self {
            style,
            input: Default::default(),
            motion: Default::default(),
            shown: false,
            title,
            client: false,
            pip_controls: motion::Menu::default(),
            drag: Default::default(),
        }
    }

    pub(crate) fn prepare(&mut self, window: &mut Window, cx: &App) -> Pixels {
        if !self.shown {
            self.shown = true;
            self.motion.borrow_mut().open();
            let motion = self.motion.clone();
            window.on_window_should_close(cx, move |window, cx| {
                Self::request_close(&motion, window, cx);
                false
            });
        }
        let mut motion = self.motion.borrow_mut();
        if !motion.closing() {
            motion.finished_closing();
        }
        if motion.animating() {
            window.request_animation_frame();
        }
        self.client = matches!(window.window_decorations(), Decorations::Client { .. });
        let inset = inset(window);
        if window.client_inset() != Some(inset) {
            window.set_client_inset(inset);
        }
        inset
    }

    fn request_close(motion: &RefCell<preferences::PopupMotion>, window: &mut Window, cx: &App) {
        let mut motion = motion.borrow_mut();
        if motion.closing() {
            return;
        }
        motion.close();
        let delay = motion.remaining_close();
        window.refresh();
        // A minimized or covered window may stop receiving frames during dismissal.
        window
            .spawn(cx, async move |cx| {
                cx.background_executor().timer(delay).await;
                let _ = cx.update(|window, _| window.remove_window());
            })
            .detach();
    }

    pub(crate) fn options(&self) -> gpui::WindowOptions {
        gpui::WindowOptions {
            window_decorations: Some(gpui::WindowDecorations::Client),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(self.title.clone()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            ..crate::app_window_options()
        }
    }

    pub(super) fn dragging(&self) -> bool {
        self.drag.get().is_some()
    }
    pub(super) fn end_drag(&self) {
        self.drag.set(None);
    }

    pub(crate) fn wrap(
        &self,
        root: Div,
        body: impl IntoElement,
        app: &SeikaApp,
        pal: Palette,
        window: &Window,
    ) -> Div {
        let (scale, reveal) = self.motion.borrow().frame();
        let pip = self.style == FrameStyle::Pip;
        let root = root.opacity(reveal).when(pip, |root| {
            let start = self.drag.clone();
            let end = self.drag.clone();
            let outside = self.drag.clone();
            root.on_mouse_down(MouseButton::Left, move |ev, window, _| {
                if ev.click_count == 2 {
                    start.set(None);
                    window.toggle_fullscreen();
                } else if !window.is_fullscreen() {
                    start.set(Some(ev.position));
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, _| end.set(None))
            .on_mouse_up_out(MouseButton::Left, move |_, _, _| outside.set(None))
        });
        let drag = self.drag.clone();
        let root = root.on_mouse_move(move |ev, window, _| {
            let Some(start) = drag.get() else { return };
            let delta = ev.position - start;
            if ev.pressed_button != Some(MouseButton::Left) {
                drag.set(None);
            } else if delta.x.abs() + delta.y.abs() >= px(3.) {
                drag.set(None);
                window.start_window_move();
            }
        });
        if let Some(tiling) = client_frame(window) {
            // Keep native bounds fixed throughout the animation.
            let inset = (inset(window) + px(100. * (1. - scale))).max(px(0.));
            let main = self.style == FrameStyle::Main;
            let overlay = self.style == FrameStyle::Call
                || (self.style == FrameStyle::Pip && self.pip_controls.visible().is_some());
            let resizable = (main || pip) && window.is_resizable() && !window.is_maximized();
            let outset = if resizable {
                px(RESIZE_OUTSET).min(inset)
            } else {
                px(0.)
            };
            let frame = div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .when(inset > px(0.), |d| {
                    d.rounded(px(pal.window_radius))
                        .shadow(vec![gpui::BoxShadow {
                            color: gpui::rgba(0x0807114a).into(),
                            offset: point(px(0.), px(4.)),
                            blur_radius: px(10.),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                })
                .when(main, |frame| frame.child(self.titlebar(app, pal, window)))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .child(body),
                )
                .when(overlay, |frame| {
                    frame.child(self.titlebar(app, pal, window))
                })
                .when(inset > px(0.), |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(pal.window_radius))
                            .border_1()
                            .border_color(pal.outline),
                    )
                })
                .when(resizable, |root| root.child(resize_handles(tiling, outset)));
            let input = self.input.clone();
            root.p(inset)
                .child(frame)
                .on_children_prepainted(move |children, window, _| {
                    if pal.window_radius > 0.
                        && let Some(frame) = children.last()
                    {
                        // Keep the entire corner reachable even where PiP's video is rounded.
                        let radius = if pip && resizable {
                            px(0.)
                        } else {
                            px(pal.window_radius)
                        };
                        input.fit(window, *frame, radius, outset);
                    } else {
                        input.reset(window);
                    }
                })
        } else {
            self.input.reset(window);
            root.relative().child(body).when(
                pip && window.is_resizable() && !window.is_fullscreen() && !window.is_maximized(),
                |root| root.child(resize_handles(Tiling::default(), px(0.))),
            )
        }
    }

    fn titlebar(&self, app: &SeikaApp, pal: Palette, window: &Window) -> Div {
        let start = self.drag.clone();
        let release = self.drag.clone();
        let outside = self.drag.clone();
        let controls = window.window_controls();
        // Maximizing is independent of dragging a resize edge on fixed-size panels.
        let zoom = controls.maximize && self.style != FrameStyle::Call;
        let maximized = window.is_maximized();
        let main = self.style == FrameStyle::Main;
        let pip = self.style == FrameStyle::Pip;
        let small = pip && compact_pip(window);
        let grip = div()
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .h_full()
            .items_center()
            .pl(px(if main { 17. } else { 0. }))
            .gap(px(9.))
            .font_family("Manrope")
            .text_size(px(15.))
            .font_weight(FontWeight::BOLD)
            .text_color(pal.text)
            .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, _| {
                if pip {
                    return;
                }
                if zoom && ev.click_count == 2 {
                    start.set(None);
                    window.zoom_window();
                } else {
                    start.set(Some(ev.position));
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, _| release.set(None))
            .on_mouse_up_out(MouseButton::Left, move |_, _, _| outside.set(None))
            .when(controls.window_menu, |grip| {
                grip.on_mouse_down(MouseButton::Right, |ev, window, _| {
                    window.show_window_menu(ev.position);
                })
            })
            .when(main, |grip| {
                grip.when_some(app.app_icon_image.as_ref(), |grip, icon| {
                    grip.child(
                        img(icon.clone())
                            .size(px(23.))
                            .flex_shrink_0()
                            .object_fit(ObjectFit::Contain),
                    )
                })
                .child(div().min_w_0().truncate().child(self.title.clone()))
            });
        let call = self.style == FrameStyle::Call;
        let button = |action: WindowButton, label| {
            let motion = self.motion.clone();
            let close = action == WindowButton::Close;
            let name = app.i18n.t(label).to_owned();
            div()
                .id(("window-control", label))
                .aria_label(name.clone())
                .w(px(if call { 26. } else { 30. }))
                .h(px(if call { 24. } else { 27. }))
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(px(if pip { 14. } else { 8. }))
                .text_color(if pip { rgb(0xffffff) } else { pal.muted })
                .cursor_pointer()
                .hover(move |style| {
                    if close {
                        style.bg(rgb(0xcc394b)).text_color(rgb(0xffffff))
                    } else if pip {
                        style.bg(gpui::rgba(0xffffff30))
                    } else {
                        style.bg(pal.item_hover).text_color(pal.text)
                    }
                })
                .on_click(move |_, window, cx| match action {
                    WindowButton::Minimize => window.minimize_window(),
                    WindowButton::Maximize => window.zoom_window(),
                    WindowButton::Close => Self::request_close(&motion, window, cx),
                })
                .tooltip(move |_, cx| cx.new(|_| ControlHint(name.clone(), pal)).into())
                .child(control_icon(action, maximized, call))
        };
        let buttons = div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .when(pip, |d| {
                d.rounded_full()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .px(px(3.))
                    .py(px(2.))
                    .bg(gpui::rgba(0x191c20c2))
            })
            .when(controls.minimize && window.is_minimizable(), |bar| {
                bar.child(button(WindowButton::Minimize, 414))
            })
            .when(zoom, |bar| {
                bar.child(button(
                    WindowButton::Maximize,
                    if maximized { 416 } else { 415 },
                ))
            })
            .child(button(WindowButton::Close, 69));
        div()
            .flex()
            .w_full()
            .flex_shrink_0()
            .items_center()
            .map(|bar| match self.style {
                FrameStyle::Main => bar
                    .h(px(HEIGHT))
                    .bg(pal.titlebar)
                    .rounded_t(px(pal.window_radius))
                    .border_b_1()
                    .border_color(pal.divider)
                    .pr(px(6.)),
                FrameStyle::Call => bar.absolute().top_0().left_0().h(px(40.)).pr(px(6.)),
                FrameStyle::Pip => self
                    .pip_controls
                    .paint(bar)
                    .absolute()
                    .top(-self.pip_controls.shift())
                    .left_0()
                    .h(px(if small { 39. } else { 51. }))
                    .pr(px(if small { 5. } else { 10. })),
            })
            .child(grip)
            .child(buttons)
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

fn control_icon(action: WindowButton, maximized: bool, call: bool) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let at = |x: f32, y: f32| {
                bounds.origin
                    + point(
                        bounds.size.width * (x / 16.),
                        bounds.size.height * (y / 16.),
                    )
            };
            let mut path = PathBuilder::stroke(px(1.2));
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
    .size(px(if call { 10. } else { 12. }))
}

fn resize_handles(tiled: Tiling, outset: Pixels) -> Div {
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
    let root = div()
        .absolute()
        .left(-outset)
        .right(-outset)
        .top(-outset)
        .bottom(-outset);
    let strip = px(4.) + outset;
    let corner = px(9.) + outset;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taskbar_windows_share_a_launcher_but_keep_distinct_titles() {
        for (style, suffix) in [
            (FrameStyle::Main, ""),
            (FrameStyle::Call, " Call"),
            (FrameStyle::Pip, " PiP"),
        ] {
            let options = WindowFrame::new(style).options();
            assert_eq!(options.app_id.as_deref(), Some(seika_core::APP_ID));
            assert!(options.icon.is_some());
            let title = options.titlebar.unwrap().title.unwrap();
            assert_eq!(title.as_ref(), format!("{}{suffix}", seika_core::APP_NAME));
        }
    }
}
