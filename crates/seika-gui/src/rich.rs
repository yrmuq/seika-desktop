//! Markdown, [spoiler], and [box] rendering. Raw HTML is escaped as literal text so only
//! Markdown, single-level [spoiler] blocks, and [box]...[/box] / [box]...[/hide] work.
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    sync::LazyLock,
    time::{Duration, Instant},
};

use ego_tree::NodeRef;
use gpui::prelude::FluentBuilder;
use gpui::{
    BorderStyle, Bounds, ClipboardItem, Context, Div, Edges, FontStyle, FontWeight, HighlightStyle,
    Hsla, InteractiveElement, InteractiveText, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, PathBuilder, Rgba, ScrollDelta, ScrollEvent, ScrollHandle, SharedString,
    StatefulInteractiveElement, StrikethroughStyle, Styled, StyledText, UnderlineStyle, canvas,
    div, point, px, quad, rgb, size,
};
use pulldown_cmark::{Event, Options, Parser, TagEnd, html};
use scraper::{ElementRef, Html, Node};
use syntect::{easy::HighlightLines, highlighting::ThemeSet, parsing::SyntaxSet};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::{
    app::SeikaApp,
    links,
    metrics::Metric,
    preview::{Source, web_url},
    theme::Palette,
};

#[derive(Clone, Default)]
struct Style {
    highlight: HighlightStyle,
    link: Option<url::Url>,
    quote: bool,
    indent: u8,
    heading: u8,
    code: bool,
    inline_code: bool,
    literal: bool,
}
#[derive(Default)]
struct Line {
    text: String,
    spans: Vec<(Range<usize>, Style)>,
    image: Option<(url::Url, String)>,
    collapsible: Option<(Option<String>, Vec<Line>)>,
    copy_box: Option<(String, bool)>,
    rule: bool,
    table: bool,
}
impl Line {
    fn push(&mut self, text: &str, style: &Style) {
        if style.code
            || style.literal
            || style.link.is_some()
            || !text.contains('.') && !text.contains("://")
        {
            self.span(text, style);
            return;
        }
        for token in text.split_inclusive(char::is_whitespace) {
            let clean = token
                .trim()
                .trim_start_matches(['(', '[', '{', '«', '"'])
                .trim_end_matches([',', '.', '!', '?', ';', ':', '»', '"', ']', '}']);
            let excess = clean
                .matches(')')
                .count()
                .saturating_sub(clean.matches('(').count());
            let suffix = (clean.len() - clean.trim_end_matches(')').len()).min(excess);
            let last = &clean[..clean.len() - suffix];
            let url = links::plain_url(last);
            if let Some(url) = url {
                let p = token.find(last).unwrap_or_default();
                self.span(&token[..p], style);
                let mut link = style.clone();
                link.link = Some(url);
                self.span(last, &link);
                self.span(&token[p + last.len()..], style);
            } else {
                self.span(token, style);
            }
        }
    }
    fn span(&mut self, text: &str, style: &Style) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        self.spans.push((start..self.text.len(), style.clone()));
    }
}
#[derive(Default)]
struct Document {
    rows: Vec<Line>,
    line: Line,
    lists: Vec<Option<u32>>,
    in_row: bool,
}

impl Document {
    fn finish(&mut self) {
        if !self.in_row && !self.line.text.is_empty() {
            self.rows.push(std::mem::take(&mut self.line));
        }
    }

    fn code(&mut self, el: ElementRef, mut style: Style) {
        let text = el.text().collect::<String>();
        style.code = true;
        static SYNTAX: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);
        static THEMES: LazyLock<ThemeSet> = LazyLock::new(ThemeSet::load_defaults);
        let token = el
            .child_elements()
            .next()
            .and_then(|e| e.attr("class"))
            .and_then(|s| s.strip_prefix("language-"));
        let syntax = token
            .filter(|_| text.len() <= 16384 && text.lines().all(|l| l.len() <= 512))
            .and_then(|s| SYNTAX.find_syntax_by_token(s));
        if let Some(syntax) = syntax {
            let mut highlighter = HighlightLines::new(syntax, &THEMES.themes["base16-ocean.dark"]);
            for line in text.split_inclusive('\n') {
                if let Ok(parts) = highlighter.highlight_line(line, &SYNTAX) {
                    for (token, part) in parts {
                        let c = token.foreground;
                        style.highlight.color =
                            Some(rgb(u32::from_be_bytes([0, c.r, c.g, c.b])).into());
                        self.line.push(part, &style);
                    }
                } else {
                    self.line.push(line, &style);
                }
            }
        } else {
            self.line.push(&text, &style);
        }
    }

    fn walk(&mut self, node: NodeRef<'_, Node>, mut style: Style, depth: u8) {
        if depth > 64 {
            return;
        }
        if let Some(t) = node.value().as_text() {
            if self.line.text.is_empty() && t.trim().is_empty() {
                return;
            }
            self.line.push(t, &style);
            return;
        }
        let Some(el) = ElementRef::wrap(node) else {
            return;
        };
        let tag = el.value().name();
        let block = matches!(
            tag,
            "p" | "div"
                | "blockquote"
                | "pre"
                | "ul"
                | "ol"
                | "li"
                | "tr"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
        );
        if block {
            self.finish();
        }
        match tag {
            "strong" => style.highlight.font_weight = Some(FontWeight::BOLD),
            "em" => style.highlight.font_style = Some(FontStyle::Italic),
            "del" => style.highlight.strikethrough = Some(StrikethroughStyle::default()),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                style.heading = tag.as_bytes()[1] - b'0';
                style.highlight.font_weight = Some(FontWeight::BOLD);
            }
            "code" => {
                style.literal = true;
                style.inline_code = true;
            }
            "pre" => {
                self.code(el, style);
                self.finish();
                return;
            }
            "br" => {
                self.line.push("\n", &style);
                return;
            }
            "hr" => {
                self.finish();
                self.rows.push(Line {
                    rule: true,
                    ..Default::default()
                });
                return;
            }
            "blockquote" => {
                style.quote = true;
                style.indent += 1;
            }
            "ol" => self.lists.push(Some(
                el.attr("start").and_then(|s| s.parse().ok()).unwrap_or(1),
            )),
            "ul" => self.lists.push(None),
            "li" => {
                style.indent = self.lists.len().saturating_sub(1) as u8;
                if let Some(Some(n)) = self.lists.last_mut() {
                    self.line.push(&format!("{n}. "), &style);
                    *n = n.saturating_add(1);
                } else {
                    self.line.push("• ", &style);
                }
            }
            "tr" => {
                self.in_row = true;
                self.line.table = true;
            }
            "td" | "th" => {
                if tag == "th" {
                    style.highlight.font_weight = Some(FontWeight::BOLD);
                }
                if !self.line.text.is_empty() {
                    self.line.push("  │  ", &style);
                }
            }
            "input" if el.attr("type") == Some("checkbox") && el.attr("disabled").is_some() => {
                self.line.push(
                    if el.attr("checked").is_some() {
                        "☑ "
                    } else {
                        "☐ "
                    },
                    &style,
                );
            }
            "img" => {
                let alt = el.attr("alt").unwrap_or_default();
                if let Some(url) = el.attr("src").and_then(web_url) {
                    self.finish();
                    self.rows.push(Line {
                        image: Some((url, alt.to_owned())),
                        ..Default::default()
                    });
                } else {
                    self.line.push(alt, &style);
                }
                return;
            }
            "a" => {
                style.literal = true;
                style.link = el.attr("href").and_then(web_url);
                if style.link.is_some() {
                    style.highlight.underline = Some(UnderlineStyle::default());
                }
            }
            "p" | "div" | "table" | "thead" | "tbody" | "tfoot" | "sup" | "sub" | "dl" | "dd"
            | "dt" => {}
            _ => return,
        }
        for child in node.children() {
            self.walk(child, style.clone(), depth + 1);
        }
        if tag == "tr" {
            self.in_row = false;
        }
        if matches!(tag, "ul" | "ol") {
            self.lists.pop();
        }
        if block {
            self.finish();
        }
    }
}

enum Segment<'a> {
    Markdown(&'a str),
    Spoiler {
        title: Option<String>,
        body: &'a str,
    },
    CopyBox {
        body: &'a str,
        hidden: bool,
    },
}

fn find_box_close(src: &str, from: usize) -> Option<(usize, usize, bool)> {
    let bytes = src.as_bytes();
    let close_box = b"[/box]";
    let close_hide = b"[/hide]";
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'[' {
            if i + close_box.len() <= bytes.len()
                && bytes[i..i + close_box.len()].eq_ignore_ascii_case(close_box)
            {
                return Some((i, i + close_box.len(), false));
            }
            if i + close_hide.len() <= bytes.len()
                && bytes[i..i + close_hide.len()].eq_ignore_ascii_case(close_hide)
            {
                return Some((i, i + close_hide.len(), true));
            }
        }
        i += 1;
    }
    None
}

fn flatten_box_text(src: &str) -> String {
    src.trim_matches(['\r', '\n'])
        .replace("\r\n", " ")
        .replace(['\r', '\n'], " ")
}

fn mask_text(src: &str) -> String {
    let flat = flatten_box_text(src);
    if flat.is_empty() {
        String::new()
    } else {
        "•".repeat(flat.chars().count().clamp(8, 16))
    }
}

fn match_spoiler_open(src: &str, start: usize) -> Option<(Option<String>, usize)> {
    let rest = src.get(start..)?;
    if rest.len() < "[spoiler]".len() || !rest.as_bytes()[..8].eq_ignore_ascii_case(b"[spoiler") {
        return None;
    }
    let after = &rest[8..];
    if after.starts_with(']') {
        return Some((None, start + 9));
    }
    if let Some(titled) = after.strip_prefix("=\"") {
        let end = titled.find("\"]")?;
        let raw_title = &titled[..end];
        if raw_title.contains('\n') {
            return None;
        }
        let clean = raw_title.trim();
        let title = (!clean.is_empty()).then(|| clean.to_owned());
        return Some((title, start + 8 + 2 + end + 2));
    }
    None
}

fn find_spoiler_close(src: &str, from: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let close = b"[/spoiler]";
    let mut i = from;
    let mut in_fence = false;
    let mut in_inline = false;
    while i < bytes.len() {
        if !in_inline && bytes[i..].starts_with(b"```") {
            in_fence = !in_fence;
            i += 3;
            continue;
        }
        if !in_fence && bytes[i] == b'`' {
            in_inline = !in_inline;
            i += 1;
            continue;
        }
        if !in_fence
            && !in_inline
            && i + close.len() <= bytes.len()
            && bytes[i..i + close.len()].eq_ignore_ascii_case(close)
        {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn split_segments(src: &str, allow_spoilers: bool) -> Vec<Segment<'_>> {
    let bytes = src.as_bytes();
    let box_open = b"[box]";
    let mut out = Vec::new();
    let mut last = 0;
    let mut i = 0;
    let mut in_fence = false;
    let mut in_inline = false;
    while i < bytes.len() {
        if !in_inline && bytes[i..].starts_with(b"```") {
            in_fence = !in_fence;
            i += 3;
            continue;
        }
        if !in_fence && bytes[i] == b'`' {
            in_inline = !in_inline;
            i += 1;
            continue;
        }
        if !in_fence && !in_inline && bytes[i] == b'[' {
            if i + box_open.len() <= bytes.len()
                && bytes[i..i + box_open.len()].eq_ignore_ascii_case(box_open)
                && let Some((close_at, next_i, hidden)) = find_box_close(src, i + box_open.len())
            {
                if i > last {
                    out.push(Segment::Markdown(&src[last..i]));
                }
                out.push(Segment::CopyBox {
                    body: src[i + box_open.len()..close_at].trim_matches(['\r', '\n']),
                    hidden,
                });
                i = next_i;
                last = i;
                continue;
            }
            if allow_spoilers
                && let Some((title, body_start)) = match_spoiler_open(src, i)
                && let Some(close_at) = find_spoiler_close(src, body_start)
            {
                if i > last {
                    out.push(Segment::Markdown(&src[last..i]));
                }
                out.push(Segment::Spoiler {
                    title,
                    body: src[body_start..close_at].trim(),
                });
                i = close_at + "[/spoiler]".len();
                last = i;
                continue;
            }
        }
        i += 1;
    }
    if last < src.len() {
        out.push(Segment::Markdown(&src[last..]));
    }
    out
}

fn parse_markdown(src: &str) -> Vec<Line> {
    let raw = src.trim();
    if raw.is_empty() {
        return Vec::new();
    }
    if !raw.contains(char::is_whitespace)
        && !raw.contains(['<', '>'])
        && links::plain_url(raw).is_some()
    {
        let mut line = Line::default();
        line.push(raw, &Style::default());
        return vec![line];
    }
    let options = Options::ENABLE_GFM
        | Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_DEFINITION_LIST
        | Options::ENABLE_SUPERSCRIPT
        | Options::ENABLE_SUBSCRIPT;
    let mut html = String::new();
    html::push_html(
        &mut html,
        Parser::new_ext(src, options).map(|event| match event {
            Event::SoftBreak => Event::HardBreak,
            Event::Html(text) | Event::InlineHtml(text) => Event::Text(text),
            other => other,
        }),
    );
    let dom = Html::parse_fragment(&html);
    let mut doc = Document::default();
    for child in dom.root_element().children() {
        doc.walk(child, Style::default(), 0);
    }
    doc.finish();
    doc.rows
}

fn parse(src: &str) -> Vec<Line> {
    parse_with_spoilers(src, true)
}

fn parse_with_spoilers(src: &str, allow_spoilers: bool) -> Vec<Line> {
    let segments = split_segments(src, allow_spoilers);
    if segments.len() == 1
        && let Segment::Markdown(chunk) = segments[0]
    {
        return parse_markdown(chunk);
    }
    let mut rows = Vec::new();
    for seg in segments {
        match seg {
            Segment::Markdown(chunk) => rows.extend(parse_markdown(chunk)),
            Segment::Spoiler { title, body } => {
                rows.push(Line {
                    collapsible: Some((title, parse_with_spoilers(body, false))),
                    ..Default::default()
                });
            }
            Segment::CopyBox { body, hidden } => {
                rows.push(Line {
                    copy_box: Some((flatten_box_text(body), hidden)),
                    ..Default::default()
                });
            }
        }
    }
    rows
}

pub(crate) fn plain_preview(src: &str, spoiler_label: &str, hidden_label: &str) -> String {
    let mut out = String::new();
    let options = Options::ENABLE_GFM
        | Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_DEFINITION_LIST
        | Options::ENABLE_SUPERSCRIPT
        | Options::ENABLE_SUBSCRIPT;
    for seg in split_segments(src, true) {
        match seg {
            Segment::Spoiler { title, .. } => {
                let label = title
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(spoiler_label);
                out.push_str(label);
            }
            Segment::CopyBox { hidden: true, .. } => {
                out.push_str(hidden_label);
            }
            Segment::CopyBox { body, .. } => {
                out.push_str(&flatten_box_text(body));
            }
            Segment::Markdown(chunk) => {
                if chunk.trim().is_empty() {
                    out.push_str(chunk);
                    continue;
                }
                let leading_newlines = chunk.chars().take_while(|c| *c == '\n').count();
                for _ in 0..leading_newlines {
                    out.push('\n');
                }
                let core = chunk.trim_matches('\n');
                let leading_indent: String = core
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .collect();
                let mut rendered = String::new();
                if !leading_indent.is_empty() && !core.starts_with("```") {
                    rendered.push_str(&leading_indent);
                }
                for event in Parser::new_ext(core, options) {
                    match event {
                        Event::Text(t) | Event::Code(t) => rendered.push_str(&t),
                        Event::Html(t) | Event::InlineHtml(t) => rendered.push_str(&t),
                        Event::SoftBreak | Event::HardBreak => rendered.push('\n'),
                        Event::End(
                            TagEnd::Paragraph
                            | TagEnd::Heading(..)
                            | TagEnd::BlockQuote(..)
                            | TagEnd::Item
                            | TagEnd::CodeBlock
                            | TagEnd::TableRow,
                        ) if !rendered.ends_with('\n') => rendered.push('\n'),
                        _ => {}
                    }
                }
                out.push_str(rendered.trim_end_matches('\n'));
                let trailing_newlines = chunk.chars().rev().take_while(|c| *c == '\n').count();
                for _ in 0..trailing_newlines {
                    out.push('\n');
                }
            }
        }
    }
    out.trim_end_matches('\n').to_owned()
}

fn single_link(rows: &[Line]) -> Option<(&url::Url, &str)> {
    if rows
        .iter()
        .any(|l| l.collapsible.is_some() || l.copy_box.is_some())
    {
        return None;
    }
    let mut links = rows.iter().flat_map(|line| {
        line.spans.iter().filter_map(move |(range, style)| {
            Some((style.link.as_ref()?, &line.text[range.clone()], style))
        })
    });
    let (url, raw, style) = links.next()?;
    (!style.literal && links.next().is_none()).then_some((url, raw))
}

fn link_color(bg: Rgba) -> Rgba {
    let channel = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = |c: Rgba| 0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b);
    let base = luminance(bg) + 0.05;
    let light = base < 0.23;
    let target = if light { rgb(0xffffff) } else { rgb(0x000000) };
    let mut color = if light { rgb(0x78cdff) } else { rgb(0x0053b0) };
    for _ in 0..16 {
        let text = luminance(color) + 0.05;
        if text.max(base) / text.min(base) >= 4.5 {
            return color;
        }
        color = color.blend(target.opacity(0.2));
    }
    target
}

struct Cached {
    src: String,
    pending: Option<oneshot::Receiver<Vec<Line>>>,
    rows: Vec<Line>,
}
#[derive(Default)]
pub(crate) struct Rich {
    cache: RefCell<HashMap<Uuid, Cached>>,
    shown: HashSet<(Uuid, usize)>,
    revealed: HashSet<(Uuid, usize)>,
    copied: HashMap<(Uuid, usize), Instant>,
    box_scrolls: RefCell<HashMap<(Uuid, usize), ScrollHandle>>,
}
impl Rich {
    pub fn trim(&mut self, max: usize) {
        if self.cache.get_mut().len() > max {
            self.cache.get_mut().clear();
        }
        if self.box_scrolls.get_mut().len() > max.saturating_mul(4) {
            self.box_scrolls.get_mut().clear();
        }
    }

    pub fn has_pending(&self) -> bool {
        self.cache.borrow().values().any(|c| c.pending.is_some())
    }

    pub fn poll(&mut self) -> bool {
        let mut dirty = false;
        for cached in self.cache.get_mut().values_mut() {
            if let Some(rx) = cached.pending.as_mut() {
                match rx.try_recv() {
                    Ok(rows) => cached.rows = rows,
                    Err(oneshot::error::TryRecvError::Empty) => continue,
                    Err(_) => {
                        let mut line = Line::default();
                        line.push(&cached.src, &Style::default());
                        cached.rows = vec![line];
                    }
                }
                cached.pending = None;
                dirty = true;
            }
        }
        dirty
    }
}

impl SeikaApp {
    fn render_lines(
        &self,
        id: Uuid,
        lines: &[Line],
        (bg, fg): (Rgba, Rgba),
        has_single: bool,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> (Div, Vec<crate::app::chat::TextRow>) {
        let normal = pal.metrics.get(Metric::Message);
        let mut body = div()
            .text_color(fg)
            .text_size(px(normal))
            .flex()
            .flex_col()
            .gap(px(4.))
            .max_w(px(532.));
        let mut rows = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            let key = format!("message-{id}-{i}");
            if let Some((url, alt)) = &line.image {
                body = body.child(self.preview(Source::External(url.clone()), key, alt, cx));
                continue;
            }
            if line.rule {
                body = body.child(div().h(px(1.)).w_full().bg(pal.border));
                continue;
            }
            if let Some((title, inner_lines)) = &line.collapsible {
                let open = self.rich.shown.contains(&(id, i));
                let label = title
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| self.i18n.t(151));
                let mut box_el = div()
                    .w_full()
                    .rounded(px(8.))
                    .bg(pal.attachment_bg)
                    .text_color(pal.attachment_text)
                    .border_1()
                    .border_color(pal.border)
                    .px(px(10.))
                    .py(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .id(SharedString::from(format!("spoiler-{id}-{i}")))
                            .cursor_pointer()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(normal))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if !app.rich.shown.remove(&(id, i)) {
                                    app.rich.shown.insert((id, i));
                                }
                                cx.notify();
                            }))
                            .child(format!("{} {label}", if open { "▾" } else { "▸" })),
                    );
                if open && !inner_lines.is_empty() {
                    let sub_id = Uuid::from_u128(
                        id.as_u128() ^ (((i as u128) + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)),
                    );
                    let (inner_div, _) = self.render_lines(
                        sub_id,
                        inner_lines,
                        (pal.attachment_bg, pal.attachment_text),
                        false,
                        pal,
                        cx,
                    );
                    box_el = box_el.child(inner_div);
                }
                body = body.child(box_el);
                continue;
            }
            if let Some((value, hidden)) = &line.copy_box {
                let is_revealed = !hidden || self.rich.revealed.contains(&(id, i));
                let display = if is_revealed {
                    value.clone()
                } else {
                    mask_text(value)
                };
                let code_size = pal.metrics.get(Metric::Code);
                let box_h = 24.0_f32.max(code_size * 1.35);
                let scroll_handle = self
                    .rich
                    .box_scrolls
                    .borrow_mut()
                    .entry((id, i))
                    .or_default()
                    .clone();
                let mut actions = div().flex().items_center().gap(px(2.)).flex_shrink_0();
                if *hidden {
                    actions = actions.child(self.render_eye_button(id, i, is_revealed, pal, cx));
                }
                actions = actions.child(self.render_copy_button(id, i, value.clone(), pal, cx));
                let content = if is_revealed {
                    let selection = self.chat.selection.range(id, i, display.len());
                    let mut highlights = Vec::new();
                    if !selection.is_empty()
                        && display.is_char_boundary(selection.start)
                        && display.is_char_boundary(selection.end)
                    {
                        let (fill, ink) = pal.selection(pal.attachment_bg);
                        highlights.push((
                            selection,
                            HighlightStyle {
                                background_color: Some(fill.into()),
                                color: Some(ink.into()),
                                ..Default::default()
                            },
                        ));
                    }
                    let styled = StyledText::new(display.clone()).with_highlights(highlights);
                    let layout = styled.layout().clone();
                    rows.push(crate::app::chat::TextRow {
                        line: i,
                        text: display,
                        links: vec![],
                        layout: layout.clone(),
                    });
                    let handle_wheel = scroll_handle.clone();
                    let handle_fade = scroll_handle.clone();
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h(px(box_h))
                        .overflow_hidden()
                        .on_scroll(cx.listener(move |_, ev: &ScrollEvent, _, cx| {
                            let max_x: f32 = handle_wheel.max_offset().x.into();
                            if max_x <= 0.5 {
                                return;
                            }
                            let cur_x: f32 = handle_wheel.offset().x.into();
                            let delta = ev.delta.pixel_delta(px(28.));
                            let dx: f32 = delta.x.into();
                            let dy: f32 = delta.y.into();
                            let raw = if dx.abs() > dy.abs() { dx } else { dy };
                            let step = if matches!(ev.delta, ScrollDelta::Lines(_)) {
                                raw * 1.5
                            } else {
                                raw
                            };
                            let next_x = (cur_x + step).clamp(-max_x, 0.0);
                            handle_wheel.set_offset(point(px(next_x), px(0.)));
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .id(SharedString::from(format!("rich-box-scroll-{id}-{i}")))
                                .track_scroll(&scroll_handle)
                                .w_full()
                                .h_full()
                                .overflow_x_scroll()
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .whitespace_nowrap()
                                        .font_family("monospace")
                                        .text_size(px(code_size))
                                        .cursor_text()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                                                let index = layout
                                                    .index_for_position(ev.position)
                                                    .unwrap_or_else(|ix| ix);
                                                app.active_field = crate::app::ActiveField::None;
                                                app.chat.selection = crate::app::chat::Selection {
                                                    id,
                                                    start: (i, index),
                                                    end: (i, index),
                                                    dragging: true,
                                                };
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(styled),
                                ),
                        )
                        .child(render_box_edge_fade(handle_fade, pal.attachment_bg))
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(box_h))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .whitespace_nowrap()
                                .font_family("monospace")
                                .text_size(px(code_size))
                                .child(display),
                        )
                        .into_any_element()
                };
                body = body.child(
                    div()
                        .w_full()
                        .rounded(px(8.))
                        .bg(pal.attachment_bg)
                        .text_color(pal.attachment_text)
                        .border_1()
                        .border_color(pal.border)
                        .pl(px(10.))
                        .pr(px(6.))
                        .py(px(6.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(4.))
                        .child(content)
                        .child(actions),
                );
                continue;
            }
            let Some((_, first)) = line.spans.first() else {
                continue;
            };
            let size = if first.heading > 0 {
                (pal.metrics.get(Metric::Heading) - f32::from(first.heading - 1) * 2.).max(normal)
            } else if first.code {
                pal.metrics.get(Metric::Code)
            } else {
                normal
            };
            let mut ranges = vec![];
            let mut actions = vec![];
            let mut text = String::new();
            let mut highlights = vec![];
            let mut badges = vec![];
            let mut originals = vec![];
            for (range, style) in &line.spans {
                let start = text.len();
                let mut h = style.highlight;
                if style.inline_code && !first.code {
                    h.background_color = Some(pal.attachment_bg.into());
                    h.color = Some(pal.attachment_text.into());
                } else if first.code
                    && let Some(c) = h.color
                    && {
                        let r = ((pal.attachment_hex >> 16) & 0xff) as f32 / 255.0;
                        let g = ((pal.attachment_hex >> 8) & 0xff) as f32 / 255.0;
                        let b = (pal.attachment_hex & 0xff) as f32 / 255.0;
                        0.2126 * r + 0.7152 * g + 0.0722 * b > 0.58
                    }
                {
                    let rgba = Rgba::from(c);
                    let lum = 0.2126 * rgba.r + 0.7152 * rgba.g + 0.0722 * rgba.b;
                    if lum > 0.45 {
                        let scale = 0.36 / lum;
                        h.color = Some(
                            Rgba {
                                r: (rgba.r * scale).clamp(0.0, 1.0),
                                g: (rgba.g * scale).clamp(0.0, 1.0),
                                b: (rgba.b * scale).clamp(0.0, 1.0),
                                a: rgba.a,
                            }
                            .into(),
                        );
                    }
                }
                let raw = &line.text[range.clone()];
                if let Some(url) = &style.link
                    && !style.literal
                {
                    let icon = self
                        .link_media(url.clone(), has_single, false)
                        .and_then(|v| v.icon);
                    // Non-breaking padding reserves a square for the favicon inside the text run.
                    text.push('\u{a0}');
                    if icon.is_some() {
                        text.extend(std::iter::repeat_n('\u{a0}', 5));
                    }
                    text.push_str(&links::label(raw, url));
                    text.push_str("\u{a0}↗\u{a0}");
                    badges.push(links::Badge {
                        range: start..text.len(),
                        icon,
                    });
                    originals.push((start..text.len(), raw.to_owned()));
                    h.color = Some(pal.attachment_text.into());
                    h.background_color = None;
                } else {
                    text.push_str(raw);
                }
                if let Some(url) = &style.link {
                    if style.literal {
                        h.color = Some(
                            link_color(h.background_color.map(Rgba::from).unwrap_or(bg)).into(),
                        );
                    }
                    actions.push(url.clone());
                    ranges.push(start..text.len());
                }
                highlights.push((start..text.len(), h));
            }
            let selection = self.chat.selection.range(id, i, text.len());
            if !selection.is_empty()
                && text.is_char_boundary(selection.start)
                && text.is_char_boundary(selection.end)
            {
                let mut styled = Vec::new();
                let (fill, ink) = pal.selection(bg);
                for (range, h) in highlights {
                    let a = selection.start.clamp(range.start, range.end);
                    let b = selection.end.clamp(range.start, range.end);
                    if range.start < a {
                        styled.push((range.start..a, h));
                    }
                    if a < b {
                        styled.push((
                            a..b,
                            HighlightStyle {
                                background_color: Some(fill.into()),
                                color: Some(ink.into()),
                                ..h
                            },
                        ));
                    }
                    if b < range.end {
                        styled.push((b..range.end, h));
                    }
                }
                highlights = styled;
            }
            let styled = StyledText::new(text.clone()).with_highlights(highlights);
            let layout = styled.layout().clone();
            rows.push(crate::app::chat::TextRow {
                line: i,
                text,
                links: originals,
                layout: layout.clone(),
            });
            let is_code = first.code;
            let raw_code = is_code.then(|| line.text.trim_end_matches('\n').to_owned());
            let block = links::badges(div(), layout.clone(), badges, pal.attachment_bg, size)
                .cursor_text()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, ev: &MouseDownEvent, _, cx| {
                        let index = layout
                            .index_for_position(ev.position)
                            .unwrap_or_else(|ix| ix);
                        app.active_field = crate::app::ActiveField::None;
                        app.chat.selection = crate::app::chat::Selection {
                            id,
                            start: (i, index),
                            end: (i, index),
                            dragging: true,
                        };
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .max_w(px(532.))
                .text_size(px(size))
                .when(!first.quote, |el| {
                    el.pl(px(f32::from(first.indent.min(8)) * 12.))
                })
                .when(first.quote, |el| {
                    el.bg(pal.attachment_bg)
                        .text_color(pal.attachment_text)
                        .rounded(px(8.))
                        .px(px(10.))
                        .py(px(6.))
                        .border_l_2()
                        .border_color(pal.accent)
                })
                .when(line.table, |el| el.border_b_1().border_color(pal.border))
                .when(is_code, |el| {
                    el.font_family("monospace")
                        .bg(pal.attachment_bg)
                        .text_color(pal.attachment_text)
                        .rounded(px(8.))
                        .p(px(8.))
                        .pr(px(34.))
                        .w_full()
                });
            let block_el = if ranges.is_empty() {
                block.child(styled).into_any_element()
            } else {
                let this = cx.weak_entity();
                block
                    .child(
                        InteractiveText::new(SharedString::from(key), styled).on_click(
                            ranges,
                            move |index, _, cx| {
                                if this
                                    .upgrade()
                                    .is_none_or(|app| app.read(cx).chat.selected().is_some())
                                {
                                    return;
                                }
                                cx.open_url(actions[index].as_str());
                            },
                        ),
                    )
                    .into_any_element()
            };
            if let Some(code_text) = raw_code {
                body = body.child(
                    div()
                        .relative()
                        .w_full()
                        .max_w(px(532.))
                        .child(block_el)
                        .child(
                            div()
                                .absolute()
                                .top(px(5.))
                                .right(px(5.))
                                .child(self.render_copy_button(id, i, code_text, pal, cx)),
                        ),
                );
            } else {
                body = body.child(block_el);
            }
        }
        (body, rows)
    }

    fn render_copy_button(
        &self,
        id: Uuid,
        idx: usize,
        value: String,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_copied = self
            .rich
            .copied
            .get(&(id, idx))
            .is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
        let icon_color = if is_copied {
            pal.success
        } else {
            pal.attachment_text
        };
        div()
            .id(SharedString::from(format!("rich-copy-{id}-{idx}")))
            .w(px(24.))
            .h(px(24.))
            .rounded(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(pal.item_hover))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                app.rich.copied.insert((id, idx), Instant::now());
                cx.notify();
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(1550))
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.rich
                            .copied
                            .retain(|_, t| t.elapsed() < Duration::from_millis(1500));
                        cx.notify();
                    });
                })
                .detach();
                cx.stop_propagation();
            }))
            .child(if is_copied {
                render_rich_check_icon(icon_color).into_any_element()
            } else {
                render_rich_copy_icon(icon_color).into_any_element()
            })
    }

    fn render_eye_button(
        &self,
        id: Uuid,
        idx: usize,
        revealed: bool,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("rich-eye-{id}-{idx}")))
            .w(px(24.))
            .h(px(24.))
            .rounded(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(pal.item_hover))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |app, _, _, cx| {
                if app.rich.revealed.remove(&(id, idx)) {
                    if let Some(handle) = app.rich.box_scrolls.borrow().get(&(id, idx)) {
                        handle.set_offset(point(px(0.), px(0.)));
                    }
                    if app.chat.selection.id == id
                        && (app.chat.selection.start.0 == idx || app.chat.selection.end.0 == idx)
                    {
                        app.chat.clear_selection();
                    }
                } else {
                    app.rich.revealed.insert((id, idx));
                }
                cx.notify();
                cx.stop_propagation();
            }))
            .child(render_rich_eye_icon(revealed, pal.attachment_text))
    }

    pub(crate) fn rich_message(
        &self,
        id: Uuid,
        src: &str,
        bg: Rgba,
        fg: Rgba,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut cache = self.rich.cache.borrow_mut();
        if cache.get(&id).is_none_or(|old| old.src != src) {
            let heavy = src.len() > 4096 || src.contains("```");
            if !heavy {
                cache.insert(
                    id,
                    Cached {
                        src: src.to_owned(),
                        pending: None,
                        rows: parse(src),
                    },
                );
            } else {
                let text = src.to_owned();
                let (tx, rx) = oneshot::channel();
                cache.insert(
                    id,
                    Cached {
                        src: text.clone(),
                        pending: Some(rx),
                        rows: vec![],
                    },
                );
                self.rt.spawn(async move {
                    static WORKERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
                    let Ok(_permit) = WORKERS.acquire().await else {
                        return;
                    };
                    if !tx.is_closed() {
                        let _ = tokio::task::spawn_blocking(move || tx.send(parse(&text))).await;
                    }
                });
            }
        }
        let cached = &cache[&id];
        let normal = pal.metrics.get(Metric::Message);
        if cached.pending.is_some() {
            return div()
                .text_color(fg)
                .text_size(px(normal))
                .flex()
                .flex_col()
                .gap(px(4.))
                .max_w(px(532.))
                .child("…");
        }
        let single = single_link(&cached.rows);
        if let Some((url, raw)) = single
            && raw == src.trim()
        {
            self.chat.rows.borrow_mut().remove(&id);
            return div()
                .text_color(fg)
                .text_size(px(normal))
                .flex()
                .flex_col()
                .gap(px(4.))
                .max_w(px(532.))
                .children(self.link_card(
                    id,
                    url.clone(),
                    Some(links::label(raw, url)),
                    pal.attachment_bg,
                    pal.attachment_text,
                    cx,
                ));
        }
        let (mut body, rows) =
            self.render_lines(id, &cached.rows, (bg, fg), single.is_some(), pal, cx);
        if let Some((url, _)) = single {
            body = body.children(self.link_card(
                id,
                url.clone(),
                None,
                pal.attachment_bg,
                pal.attachment_text,
                cx,
            ));
        }
        self.chat.rows.borrow_mut().insert(id, rows);
        body
    }
}

fn render_box_edge_fade(handle: ScrollHandle, bg: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let max_x: f32 = handle.max_offset().x.into();
            if max_x <= 0.5 {
                return;
            }
            let cur_x: f32 = handle.offset().x.into();
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            let steps = 16usize;
            let right_rem = (max_x + cur_x).max(0.0);
            if right_rem > 0.5 {
                let fade_w = 24.0_f32.min(w);
                let strip_w = fade_w / steps as f32;
                let start_x = x + w - fade_w;
                for s in 0..steps {
                    let t = (s + 1) as f32 / steps as f32;
                    let color = Rgba {
                        r: bg.r,
                        g: bg.g,
                        b: bg.b,
                        a: bg.a * t * t,
                    };
                    window.paint_quad(quad(
                        Bounds::new(
                            point(px(start_x + s as f32 * strip_w), px(y)),
                            size(px(strip_w + 0.5), px(h)),
                        ),
                        px(0.),
                        color,
                        Edges::all(px(0.)),
                        Hsla::transparent_black(),
                        BorderStyle::Solid,
                    ));
                }
            }
            let left_rem = (-cur_x).max(0.0);
            if left_rem > 0.5 {
                let fade_w = 14.0_f32.min(w);
                let strip_w = fade_w / steps as f32;
                for s in 0..steps {
                    let t = (steps - s) as f32 / steps as f32;
                    let color = Rgba {
                        r: bg.r,
                        g: bg.g,
                        b: bg.b,
                        a: bg.a * t * t,
                    };
                    window.paint_quad(quad(
                        Bounds::new(
                            point(px(x + s as f32 * strip_w), px(y)),
                            size(px(strip_w + 0.5), px(h)),
                        ),
                        px(0.),
                        color,
                        Edges::all(px(0.)),
                        Hsla::transparent_black(),
                        BorderStyle::Solid,
                    ));
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

fn render_rich_copy_icon(color: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let mut back = PathBuilder::stroke(px(1.3));
            back.move_to(point(px(x + 2.5), px(y + 9.5)));
            back.line_to(point(px(x + 2.5), px(y + 2.5)));
            back.line_to(point(px(x + 9.5), px(y + 2.5)));
            if let Ok(path) = back.build() {
                window.paint_path(path, color);
            }
            let mut front = PathBuilder::stroke(px(1.3));
            front.move_to(point(px(x + 5.0), px(y + 5.0)));
            front.line_to(point(px(x + 12.0), px(y + 5.0)));
            front.line_to(point(px(x + 12.0), px(y + 12.0)));
            front.line_to(point(px(x + 5.0), px(y + 12.0)));
            front.close();
            if let Ok(path) = front.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(14.))
}

fn render_rich_check_icon(color: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let mut check = PathBuilder::stroke(px(1.6));
            check.move_to(point(px(x + 2.5), px(y + 7.5)));
            check.line_to(point(px(x + 5.8), px(y + 11.0)));
            check.line_to(point(px(x + 11.8), px(y + 3.5)));
            if let Ok(path) = check.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(14.))
}

fn render_rich_eye_icon(revealed: bool, color: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x: f32 = bounds.origin.x.into();
            let y: f32 = bounds.origin.y.into();
            let cy = y + 7.0;
            let mut eye = PathBuilder::stroke(px(1.3));
            eye.move_to(point(px(x + 1.5), px(cy)));
            eye.line_to(point(px(x + 4.5), px(y + 3.5)));
            eye.line_to(point(px(x + 9.5), px(y + 3.5)));
            eye.line_to(point(px(x + 12.5), px(cy)));
            eye.line_to(point(px(x + 9.5), px(y + 10.5)));
            eye.line_to(point(px(x + 4.5), px(y + 10.5)));
            eye.close();
            if let Ok(path) = eye.build() {
                window.paint_path(path, color);
            }
            let mut pupil = PathBuilder::stroke(px(1.5));
            pupil.move_to(point(px(x + 6.2), px(cy)));
            pupil.line_to(point(px(x + 7.8), px(cy)));
            if let Ok(path) = pupil.build() {
                window.paint_path(path, color);
            }
            if revealed {
                let mut slash = PathBuilder::stroke(px(1.4));
                slash.move_to(point(px(x + 2.5), px(y + 11.5)));
                slash.line_to(point(px(x + 11.5), px(y + 2.5)));
                if let Ok(path) = slash.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .size(px(14.))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn html_is_escaped_and_markdown_works() {
        let lines = parse("**hello** <i>мир</i> [click](javascript:alert) <script>bad()</script>");
        assert_eq!(lines.len(), 1);
        assert_eq!(
            lines[0].text,
            "hello <i>мир</i> click <script>bad()</script>"
        );
        assert!(lines[0].spans.iter().all(|(_, s)| s.link.is_none()));
        assert!(
            lines[0]
                .spans
                .iter()
                .any(|(_, s)| s.highlight.font_weight.is_some())
        );
        assert!(
            lines[0]
                .spans
                .iter()
                .all(|(_, s)| s.highlight.font_style.is_none())
        );
    }
    #[test]
    fn bbcode_spoilers_only() {
        let lines = parse("[spoiler]secret[/spoiler]\n[spoiler=\"Log\"]**err** line[/spoiler]");
        assert_eq!(lines.len(), 2);
        let (t0, b0) = lines[0].collapsible.as_ref().unwrap();
        assert!(t0.is_none());
        assert_eq!(b0[0].text, "secret");
        let (t1, b1) = lines[1].collapsible.as_ref().unwrap();
        assert_eq!(t1.as_deref(), Some("Log"));
        assert_eq!(b1[0].text, "err line");
        assert!(b1.iter().all(|l| l.collapsible.is_none()));

        for legacy in [
            "||hidden||",
            "<details><summary>x</summary>y</details>",
            "<spoiler>x</spoiler>",
        ] {
            assert!(
                parse(legacy).iter().all(|l| l.collapsible.is_none()),
                "{legacy}"
            );
        }
    }
    #[test]
    fn automatic_links_preserve_text_and_ignore_code() {
        let lines =
            parse("Сайт (https://example.org/x_(y)), www.example.org. `https://example.org/code`");
        let links: Vec<_> = lines[0]
            .spans
            .iter()
            .filter_map(|(range, style)| style.link.as_ref().map(|_| &lines[0].text[range.clone()]))
            .collect();
        assert_eq!(links, ["https://example.org/x_(y)", "www.example.org"]);
        assert!(
            parse("file:///etc/hosts javascript:alert(1)")[0]
                .spans
                .iter()
                .all(|(_, s)| s.link.is_none())
        );
    }
    #[test]
    fn only_a_single_plain_link_produces_a_card() {
        for src in [
            "https://one.org и https://two.org",
            "[текст](https://example.org)",
            "`https://example.org`",
            "[spoiler]https://example.org[/spoiler]",
        ] {
            assert!(single_link(&parse(src)).is_none(), "{src}");
        }
        for src in [
            "https://youtu.be/_123456789_",
            "https://Example.org/a~b~c?x=5&y=4",
            "www.Example.org",
        ] {
            let rows = parse(src);
            assert_eq!(single_link(&rows).unwrap().1, src);
        }
        let rows = parse("Посмотри тут https://youtu.be/7lCDEYXw3mM?t=8, интересно!");
        assert_eq!(
            single_link(&rows).unwrap().1,
            "https://youtu.be/7lCDEYXw3mM?t=8"
        );
    }
    #[test]
    fn markdown_features() {
        let lines = parse(
            "# Привет\n\n> quoted\n\n- [x] ok\n\n[a](https://example.org)\n\n![photo](https://example.org/a.png)\n\n|a|b|\n|-|-|\n|1|2|\n\n```rust\nlet a=1;\n```",
        );
        assert_eq!(lines[0].spans[0].1.heading, 1);
        assert!(lines.iter().any(|l| l.text.contains("☑")));
        assert!(lines.iter().any(|l| l.image.is_some()));
        assert!(lines.iter().any(|l| l.table));
        assert!(
            lines
                .iter()
                .flat_map(|l| &l.spans)
                .any(|(_, s)| s.link.is_some())
        );
        assert!(lines.iter().flat_map(|l| &l.spans).any(|(_, s)| s.quote));
        assert!(lines.last().unwrap().spans.len() > 1);
    }
    #[test]
    fn plain_preview_strips_markdown_and_hides_spoilers() {
        assert_eq!(
            plain_preview("**Жирный** и *курсив*, `код`.", "Спойлер", "Скрыто"),
            "Жирный и курсив, код."
        );
        assert_eq!(
            plain_preview(
                "[ссылка](https://example.org)\nВторая строка",
                "Спойлер",
                "Скрыто"
            ),
            "ссылка\nВторая строка"
        );
        assert_eq!(
            plain_preview("[spoiler=\"Лог\"]секрет[/spoiler]", "Спойлер", "Скрыто"),
            "Лог"
        );
        assert_eq!(
            plain_preview("[spoiler]секрет[/spoiler]", "Спойлер", "Скрыто"),
            "Спойлер"
        );
        assert_eq!(
            plain_preview("[box]192.168.1.10[/box]", "Спойлер", "Скрыто"),
            "192.168.1.10"
        );
        assert_eq!(
            plain_preview("[box]sk-live-secret[/hide]", "Спойлер", "Скрыто"),
            "Скрыто"
        );
    }

    #[test]
    fn box_and_hide_flatten_to_single_line_raw_text() {
        let lines =
            parse("[box]\n**raw** line\n  indent\n[/box]\n[box]sec`ret[/hide]\n`[box]lit[/box]`");
        assert_eq!(
            lines[0].copy_box.as_ref(),
            Some(&("**raw** line   indent".to_owned(), false))
        );
        assert_eq!(
            lines[1].copy_box.as_ref(),
            Some(&("sec`ret".to_owned(), true))
        );
        assert!(lines[2].copy_box.is_none());
        assert!(lines[2].text.contains("[box]lit[/box]"));
        assert_eq!(
            plain_preview("[box]\na\n  b\n[/box]", "Спойлер", "Скрыто"),
            "a   b"
        );
        assert_eq!(mask_text("a\n\nb"), "••••••••");
    }
}
