use super::*;
use gpui::{ScrollEvent, WindowTextSystem};

const BASE: f32 = 44.;
const CHROME: f32 = 2. * (8. + 1.); // Padding and border around the input row.
const MAX: f32 = 3. * (BASE + CHROME) - CHROME;

fn height(rows: usize, line_height: Pixels) -> Pixels {
    (px(BASE) + line_height * rows.saturating_sub(1)).min(px(MAX))
}

pub(super) fn clean_input(field: ActiveField, text: &str) -> std::borrow::Cow<'_, str> {
    if field != ActiveField::MessageDraft {
        text.trim_end_matches(['\r', '\n']).into()
    } else if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        text.into()
    }
}

// Offsets refer to the unmodified draft. A soft wrap consumes no character.
struct Row {
    start: usize,
    line: ShapedLine,
}

impl Row {
    fn end(&self) -> usize {
        self.start + self.line.len()
    }
}

fn rows(
    text: SharedString,
    width: Pixels,
    font_size: Pixels,
    mut run: TextRun,
    system: &WindowTextSystem,
) -> Vec<Row> {
    let mut result = Vec::new();
    let mut base = 0;
    let paragraphs = system
        .shape_text(
            text,
            font_size,
            std::slice::from_ref(&run),
            Some(width),
            None,
        )
        .unwrap_or_default();
    for paragraph in paragraphs {
        let mut start = 0;
        let breaks = paragraph
            .wrap_boundaries()
            .iter()
            .map(|b| paragraph.runs()[b.run_ix].glyphs[b.glyph_ix].index);
        for end in breaks.chain([paragraph.len()]) {
            if end <= start && !paragraph.text.is_empty() {
                continue;
            }
            let part = &paragraph.text[start..end];
            run.len = part.len();
            result.push(Row {
                start: base + start,
                line: system.shape_line(
                    part.to_owned().into(),
                    font_size,
                    std::slice::from_ref(&run),
                    None,
                ),
            });
            start = end;
        }
        base += paragraph.len() + 1;
    }
    result
}

#[derive(Default)]
pub(super) struct Viewport {
    rows: Vec<Row>,
    text: SharedString,
    bounds: Bounds<Pixels>,
    font_size: Pixels,
    color: Hsla,
    line_height: Pixels,
    scroll: Pixels,
    cursor: Option<usize>,
    row_hint: Option<usize>,
    preferred_x: Option<Pixels>,
    height: motion::Spring,
    last_frame: Option<Instant>,
}

impl Viewport {
    fn height(&self) -> Pixels {
        px(self.height.value.clamp(BASE, MAX))
    }

    fn animate(&mut self, window: &Window) {
        let now = Instant::now();
        let target = height(self.rows.len(), self.line_height);
        let Some(last) = self.last_frame.replace(now) else {
            self.height.snap(target.into());
            if target != self.bounds.size.height {
                window.request_animation_frame();
            }
            return;
        };
        let dt = now.duration_since(last).as_secs_f32();
        self.height.target = target.into();
        if self.height.step_px(dt, 900., 60.) {
            window.request_animation_frame();
        }
    }

    fn max_scroll(&self) -> Pixels {
        (self.line_height * self.rows.len() - self.bounds.size.height).max(px(0.))
    }

    fn scroll_by(&mut self, dy: Pixels) {
        self.scroll = (self.scroll - dy).clamp(px(0.), self.max_scroll());
    }

    fn top(&self) -> Pixels {
        self.bounds.top() - self.scroll
            + (self.bounds.size.height - self.line_height * self.rows.len()).max(px(0.)) * 0.5
    }

    fn cursor_row(&self, byte: usize) -> usize {
        if let Some(i) = self.row_hint
            && let Some(row) = self.rows.get(i)
            && (row.start..=row.end()).contains(&byte)
        {
            return i;
        }
        self.rows
            .partition_point(|r| r.start <= byte)
            .saturating_sub(1)
    }

    fn hit(&mut self, position: Point<Pixels>) -> usize {
        self.preferred_x = None;
        if self.rows.is_empty() {
            return 0;
        }
        let i = (((position.y - self.top()) / self.line_height).floor() as usize)
            .min(self.rows.len() - 1);
        let row = &self.rows[i];
        self.row_hint = Some(i);
        row.start
            + row
                .line
                .closest_index_for_x(position.x - self.bounds.left())
    }

    fn move_to(&mut self, byte: usize, key: &str) -> Option<usize> {
        let i = self.cursor_row(byte);
        let row = self.rows.get(i)?;
        let (target, index) = match key {
            "home" => (i, row.start),
            "end" => (i, row.end()),
            _ => {
                let x = *self
                    .preferred_x
                    .get_or_insert_with(|| row.line.x_for_index(byte - row.start));
                let next = if key == "up" {
                    i.saturating_sub(1)
                } else {
                    (i + 1).min(self.rows.len() - 1)
                };
                let row = &self.rows[next];
                (next, row.start + row.line.closest_index_for_x(x))
            }
        };
        self.row_hint = Some(target);
        Some(index)
    }

    fn reveal(&mut self, row: usize) {
        let y = self.line_height * row;
        self.scroll = self
            .scroll
            .min(y)
            .max(y + self.line_height - self.bounds.size.height);
    }

    fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        draft: &DraftText,
        window: &mut Window,
        cx: &mut App,
    ) {
        let width = (bounds.size.width - px(7.)).max(px(1.));
        let color = draft.pal.text.into();
        let changed = self.bounds.size.width != bounds.size.width
            || self.font_size != draft.font_size
            || self.text != draft.text
            || self.color != color;
        let resized = self.bounds.size.height != bounds.size.height;
        self.bounds = bounds;
        if changed {
            self.font_size = draft.font_size;
            self.line_height = (draft.font_size * 1.45).max(px(22.));
            self.color = color;
            self.text = draft.text.clone();
            let run = TextRun {
                len: self.text.len(),
                font: window.text_style().font(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            self.rows = rows(
                self.text.clone(),
                width,
                self.font_size,
                run,
                window.text_system(),
            );
            self.row_hint = None;
            self.preferred_x = None;
        }
        self.animate(window);
        let cursor = self.cursor_row(draft.cursor);
        if changed || resized || self.cursor != Some(draft.cursor) {
            self.reveal(cursor);
        }
        self.cursor = Some(draft.cursor);
        self.scroll = self.scroll.clamp(px(0.), self.max_scroll());
        let top = self.top();
        let h = self.line_height;
        let mut selection: Hsla = draft.pal.accent.into();
        selection.a = 0.35;
        let first = (self.scroll / h).floor() as usize;
        let last = first + (bounds.size.height / h).ceil() as usize + 1;
        for (i, row) in self.rows.iter().enumerate().take(last).skip(first) {
            let origin = point(bounds.left(), top + h * i);
            let x = |byte: usize| {
                row.line
                    .x_for_index(byte.clamp(row.start, row.end()) - row.start)
            };
            if draft.active
                && !draft.selection.is_empty()
                && draft.selection.start <= row.end()
                && draft.selection.end > row.start
            {
                let left = x(draft.selection.start);
                let mut right = x(draft.selection.end);
                if draft.selection.end > row.end()
                    && self.text.as_bytes().get(row.end()) == Some(&b'\n')
                {
                    right += px(4.);
                }
                if right > left {
                    window.paint_quad(fill(
                        Bounds::new(point(origin.x + left, origin.y), size(right - left, h)),
                        selection,
                    ));
                }
            }
            let _ = row.line.paint(origin, h, TextAlign::Left, None, window, cx);
            if i == cursor && draft.caret && draft.selection.is_empty() && window.is_window_active()
            {
                let pos = point(origin.x + x(draft.cursor), origin.y + px(1.));
                window.paint_quad(fill(
                    Bounds::new(pos, size(px(2.), h - px(2.))),
                    draft.pal.accent,
                ));
            }
        }
        let overflow = self.max_scroll();
        if overflow > px(0.) {
            let track = bounds.size.height;
            let thumb = (track * (track / (track + overflow))).max(px(14.));
            let y = (track - thumb) * (self.scroll / overflow);
            let mut muted: Hsla = draft.pal.muted.into();
            muted.a = 0.55;
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(bounds.right() - px(3.), bounds.top() + y),
                        size(px(3.), thumb),
                    ),
                    muted,
                )
                .corner_radii(px(1.5)),
            );
        }
    }
}

struct DraftText {
    text: SharedString,
    font_size: Pixels,
    cursor: usize,
    selection: Range<usize>,
    active: bool,
    caret: bool,
    pal: Palette,
}

impl SeikaApp {
    pub(crate) fn composer_extra_height(&self) -> Pixels {
        self.chat.composer.borrow().height() - px(BASE)
    }

    pub(super) fn draft_hit(&self, p: Point<Pixels>) -> usize {
        let byte = self.chat.composer.borrow_mut().hit(p);
        self.message_draft[..self.message_draft.floor_char_boundary(byte)]
            .chars()
            .count()
    }

    pub(super) fn draft_navigation(&mut self, key: &str, ctrl: bool, shift: bool) -> bool {
        let field = ActiveField::MessageDraft;
        if self.active_field != field {
            return false;
        }
        let mut view = self.chat.composer.borrow_mut();
        if matches!(key, "left" | "right" | "home" | "end" | "up" | "down") {
            view.cursor = None;
        }
        if !matches!(key, "up" | "down") {
            view.preferred_x = None;
        }
        if ctrl
            || !matches!(key, "up" | "down" | "home" | "end")
            || view.text.as_str() != self.message_draft
        {
            view.row_hint = None;
            return false;
        }
        let sel = self.field_selection(field);
        let Some(byte) = view.move_to(char_to_byte_idx(&self.message_draft, sel.cursor), key)
        else {
            return false;
        };
        let cursor = self.message_draft[..byte].chars().count();
        let anchor = if shift { sel.anchor } else { cursor };
        self.input_selections
            .insert(field, FieldSelection { anchor, cursor });
        true
    }

    pub(crate) fn render_draft_input(
        &self,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let field = ActiveField::MessageDraft;
        let sel = self.field_selection(field);
        let (start, end) = sel.range();
        let byte = |index| char_to_byte_idx(&self.message_draft, index);
        let active = self.active_field == field;
        let draft = DraftText {
            text: self.message_draft.clone().into(),
            font_size: px(pal.metrics.get(Metric::Composer)),
            cursor: byte(sel.cursor),
            selection: byte(start)..byte(end),
            active,
            caret: active && self.blink_visible,
            pal,
        };
        let viewport = self.chat.composer.clone();
        let height = viewport.borrow().height();
        div()
            .id("input-message-draft")
            .relative()
            .w_full()
            .min_w_0()
            .h(height)
            .overflow_hidden()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, ev, window, cx| {
                    app.chat.clear_selection();
                    app.handle_input_mouse_down(field, ev, window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                    if app.active_field != field {
                        app.select_field_end(field);
                    }
                    app.menus.message.show(chat::Popup::Paste(ev.position));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|app, ev: &ScrollEvent, _, cx| {
                let mut view = app.chat.composer.borrow_mut();
                let dy = ev.delta.pixel_delta(view.line_height).y;
                view.scroll_by(dy);
                cx.stop_propagation();
                cx.notify();
            }))
            .when(draft.text.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .text_color(pal.muted)
                        .text_size(draft.font_size)
                        .whitespace_nowrap()
                        .child(self.i18n.t(407).to_owned()),
                )
            })
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        viewport.borrow_mut().paint(bounds, &draft, window, cx);
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_preserves_blank_lines_and_normalizes_clipboard_endings() {
        let text = "один\r\n\r\nтри🙂\rчетыре\n\n";
        assert_eq!(
            clean_input(ActiveField::MessageDraft, text),
            "один\n\nтри🙂\nчетыре\n\n"
        );
        assert_eq!(clean_input(ActiveField::MessageDraft, "\n"), "\n");
        assert_eq!(clean_input(ActiveField::ChatSearch, "name\r\n"), "name");
    }

    #[test]
    fn height_adds_one_row_at_a_time_until_three_original_panels() {
        let h = px(23.2);
        assert_eq!(height(1, h), px(44.));
        assert_eq!(height(2, h), px(44.) + h);
        assert_eq!(height(3, h), px(44.) + h * 2.);
        assert!(height(7, h) >= h * 7.);
        assert_eq!(
            height(1000, h) + px(CHROME),
            (height(1, h) + px(CHROME)) * 3.
        );
        assert_eq!(height(1000, px(37.7)), px(MAX));
    }

    #[test]
    fn draft_rows_use_font_width_and_keep_utf8_offsets_across_wraps() {
        let platform = gpui_platform::current_platform(true);
        let system = gpui::TextSystem::new(platform.text_system());
        system
            .add_fonts(vec![std::borrow::Cow::Borrowed(include_bytes!(
                "../../../assets/fonts/Inter-Regular.ttf"
            ))])
            .unwrap();
        let system = WindowTextSystem::new(Arc::new(system));
        let layout = |text: &str, width: f32| {
            let run = TextRun {
                len: text.len(),
                font: gpui::font("Inter"),
                color: gpui::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            rows(text.to_owned().into(), px(width), px(16.), run, &system)
        };
        let text = "АБ\n\nДЕЁ🙂\n";
        let lines = layout(text, 600.);
        assert_eq!(
            lines
                .iter()
                .map(|r| &text[r.start..r.end()])
                .collect::<Vec<_>>(),
            ["АБ", "", "ДЕЁ🙂", ""]
        );
        let mut view = Viewport {
            rows: lines,
            line_height: px(24.),
            bounds: Bounds::new(point(px(10.), px(10.)), size(px(600.), px(48.))),
            ..Default::default()
        };
        assert_eq!(view.hit(point(px(12.), px(44.))), "АБ\n".len());
        view.reveal(3);
        assert_eq!(view.scroll, px(48.));
        assert_eq!(view.hit(point(px(100.), px(24.))), text.len() - 1);
        view.scroll_by(px(18.));
        assert_eq!(view.scroll, px(30.));
        view.scroll_by(px(-100.));
        assert_eq!(view.scroll, view.max_scroll());
        assert_eq!(view.move_to(text.len(), "up"), Some("АБ\n\n".len()));
        assert_eq!(view.move_to("АБ\n\n".len(), "end"), Some(text.len() - 1));
        view.reveal(0);
        assert_eq!(view.scroll, px(0.));
        let long = "Примербезпробелов".repeat(12);
        view.rows = layout(&long, 90.);
        assert!(view.rows.len() > layout(&long, 380.).len());
        assert_eq!(
            view.rows
                .iter()
                .map(|r| &long[r.start..r.end()])
                .collect::<String>(),
            long
        );
        let end = view.move_to(0, "end").unwrap();
        assert_eq!(view.cursor_row(end), 0);
        assert_eq!(
            view.move_to(end, "down").map(|byte| view.cursor_row(byte)),
            Some(1)
        );
    }
}
