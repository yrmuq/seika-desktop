//! Markdown and inert HTML share a single allowlist. No DOM or raw attributes
//! enter the UI. Parsing and syntax highlighting happen off the render thread.
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    sync::LazyLock,
};

use ego_tree::NodeRef;
use gpui::prelude::FluentBuilder;
use gpui::{
    Context, Div, FontStyle, FontWeight, HighlightStyle, InteractiveElement, InteractiveText,
    MouseButton, MouseDownEvent, ParentElement, Rgba, SharedString, StatefulInteractiveElement,
    StrikethroughStyle, Styled, StyledText, UnderlineStyle, div, px, rgb,
};
use pulldown_cmark::{Event, Options, Parser, html};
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
    spoiler: bool,
    quote: bool,
    indent: u8,
    heading: u8,
    code: bool,
    inline_code: bool,
    literal: bool,
    size: Option<u8>,
}
#[derive(Default)]
struct Line {
    text: String,
    spans: Vec<(Range<usize>, Style)>,
    image: Option<(url::Url, String)>,
    collapsible: Option<(String, String)>,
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
    in_spoiler: bool,
    in_row: bool,
}
fn color(value: &str) -> Option<gpui::Hsla> {
    let s = value.trim().to_ascii_lowercase();
    let n = match s.as_str() {
        "red" => 0xff0000,
        "blue" => 0x0000ff,
        "green" => 0x008000,
        "yellow" => 0xffff00,
        "purple" => 0x800080,
        "orange" => 0xffa500,
        "white" => 0xffffff,
        "black" => 0,
        "gray" | "grey" => 0x808080,
        "pink" => 0xffc0cb,
        _ => {
            let hex = s.strip_prefix('#')?;
            let n = u32::from_str_radix(hex, 16).ok()?;
            match hex.len() {
                6 => n,
                3 => ((n & 0xf00) << 8 | (n & 0xf0) << 4 | n & 15) * 17,
                _ => return None,
            }
        }
    };
    Some(rgb(n).into())
}

fn formatting(el: ElementRef, style: &mut Style) {
    if let Some(value) = el.attr("color") {
        style.highlight.color = color(value);
    }
    for css in el.attr("style").unwrap_or_default().split(';') {
        let Some((name, value)) = css.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim() {
            "color" => style.highlight.color = color(value),
            "background-color" => style.highlight.background_color = color(value),
            "font-size" => {
                style.size = value
                    .strip_suffix("px")
                    .and_then(|v| v.parse::<u8>().ok())
                    .map(|n| n.clamp(8, 40))
            }
            "font-weight" if matches!(value, "bold" | "700" | "800" | "900") => {
                style.highlight.font_weight = Some(FontWeight::BOLD)
            }
            "font-style" if value == "italic" => {
                style.highlight.font_style = Some(FontStyle::Italic)
            }
            "text-decoration" if value == "underline" => {
                style.highlight.underline = Some(UnderlineStyle::default())
            }
            "text-decoration" if value == "line-through" => {
                style.highlight.strikethrough = Some(StrikethroughStyle::default())
            }
            _ => {}
        }
    }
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
            if style.code || style.literal || !t.contains("||") {
                style.spoiler |= self.in_spoiler;
                self.line.push(t, &style);
            } else {
                for (i, piece) in t.split("||").enumerate() {
                    if i > 0 {
                        self.in_spoiler = !self.in_spoiler;
                    }
                    let mut part = style.clone();
                    part.spoiler |= self.in_spoiler;
                    self.line.push(piece, &part);
                }
            }
            return;
        }
        let Some(el) = ElementRef::wrap(node) else {
            return;
        };
        let tag = el.value().name();
        let block = matches!(
            tag,
            "p" | "div"
                | "section"
                | "blockquote"
                | "pre"
                | "ul"
                | "ol"
                | "li"
                | "tr"
                | "dt"
                | "dd"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "summary"
                | "details"
        );
        if block {
            self.finish();
        }
        match tag {
            "b" | "strong" => style.highlight.font_weight = Some(FontWeight::BOLD),
            "i" | "em" | "cite" => style.highlight.font_style = Some(FontStyle::Italic),
            "ins" | "u" => style.highlight.underline = Some(UnderlineStyle::default()),
            "del" | "s" | "strike" => {
                style.highlight.strikethrough = Some(StrikethroughStyle::default())
            }
            "mark" => {
                style.highlight.background_color = Some(rgb(0xffdf75).into());
                style.highlight.color = Some(rgb(0x171717).into());
            }
            "spoiler" => style.spoiler = true,
            "details" => {
                if let Some(sum) = el
                    .children()
                    .filter_map(ElementRef::wrap)
                    .find(|c| c.value().name().eq_ignore_ascii_case("summary"))
                {
                    let summary_text = sum.text().collect::<String>().trim().to_owned();
                    let raw_inner = el.inner_html();
                    let body_text =
                        if let Some(end) = raw_inner.to_ascii_lowercase().find("</summary>") {
                            raw_inner[end + "</summary>".len()..].trim().to_owned()
                        } else {
                            String::new()
                        };
                    if !summary_text.is_empty() && !body_text.is_empty() {
                        self.finish();
                        self.rows.push(Line {
                            collapsible: Some((summary_text, body_text)),
                            ..Default::default()
                        });
                        return;
                    }
                }
                style.spoiler = true;
            }
            "span" if el.attr("class") == Some("spoiler") => style.spoiler = true,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                style.heading = tag.as_bytes()[1] - b'0';
                style.highlight.font_weight = Some(FontWeight::BOLD);
            }
            "code" | "kbd" | "samp" => {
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
                if let Some(url) = el
                    .attr("src")
                    .and_then(web_url)
                    .filter(|_| !self.in_spoiler && !style.spoiler)
                {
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
            "span" | "font" | "div" | "p" | "section" | "summary" | "table" | "thead" | "tbody"
            | "tfoot" | "dl" | "dd" | "dt" | "sup" | "sub" | "small" | "big" | "abbr" | "q"
            | "time" | "figure" | "figcaption" => {}
            _ => return,
        }
        formatting(el, &mut style);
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

fn parse(src: &str) -> Vec<Line> {
    // A standalone URL may contain Markdown delimiters in its path or query.
    let raw = src.trim();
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
            _ => event,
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
fn single_link(rows: &[Line]) -> Option<(&url::Url, &str)> {
    let mut links = rows.iter().flat_map(|line| {
        line.spans.iter().filter_map(move |(range, style)| {
            Some((style.link.as_ref()?, &line.text[range.clone()], style))
        })
    });
    let (url, raw, style) = links.next()?;
    (!style.literal && !style.spoiler && links.next().is_none()).then_some((url, raw))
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
    shown: HashSet<(Uuid, usize, usize)>,
}
impl Rich {
    pub fn trim(&mut self, max: usize) {
        if self.cache.get_mut().len() > max {
            self.cache.get_mut().clear();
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
            let heavy = src.len() > 4096 || src.contains("```") || src.contains("<pre");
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
        let mut body = div()
            .text_color(fg)
            .text_size(px(normal))
            .flex()
            .flex_col()
            .gap(px(4.))
            .max_w(px(532.));
        if cached.pending.is_some() {
            return body.child("…");
        }
        let single = single_link(&cached.rows);
        if let Some((url, raw)) = single
            && raw == src.trim()
        {
            self.chat.rows.borrow_mut().remove(&id);
            return body.children(self.link_card(
                id,
                url.clone(),
                Some(links::label(raw, url)),
                pal.attachment_bg,
                pal.attachment_text,
                cx,
            ));
        }
        let mut rows = Vec::new();
        for (i, line) in cached.rows.iter().enumerate() {
            let key = format!("message-{id}-{i}");
            if let Some((url, alt)) = &line.image {
                body = body.child(self.preview(Source::External(url.clone()), key, alt, cx));
                continue;
            }
            if line.rule {
                body = body.child(div().h(px(1.)).w_full().bg(pal.border));
                continue;
            }
            if let Some((summary, details_body)) = &line.collapsible {
                let open = self.rich.shown.contains(&(id, i, 0));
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
                            .id(SharedString::from(format!("details-{id}-{i}")))
                            .cursor_pointer()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(normal))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if !app.rich.shown.remove(&(id, i, 0)) {
                                    app.rich.shown.insert((id, i, 0));
                                }
                                cx.notify();
                            }))
                            .child(format!("{} {summary}", if open { "▾" } else { "▸" })),
                    );
                if open {
                    let inner = if details_body.to_ascii_lowercase().contains("<details") {
                        div()
                            .font_family("monospace")
                            .text_size(px(pal.metrics.get(Metric::Code)))
                            .text_color(pal.attachment_text)
                            .child(details_body.clone())
                    } else {
                        let sub_id = Uuid::from_u128(
                            id.as_u128() ^ (((i as u128) + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)),
                        );
                        self.rich_message(
                            sub_id,
                            details_body,
                            pal.attachment_bg,
                            pal.attachment_text,
                            pal,
                            cx,
                        )
                    };
                    box_el = box_el.child(inner);
                }
                body = body.child(box_el);
                continue;
            }
            let Some((_, first)) = line.spans.first() else {
                continue;
            };
            let mut size = if first.heading > 0 {
                (pal.metrics.get(Metric::Heading) - f32::from(first.heading - 1) * 2.).max(normal)
            } else if first.code {
                pal.metrics.get(Metric::Code)
            } else {
                normal
            };
            if let Some(n) = first.size {
                size = n.into();
            }
            let mut ranges = vec![];
            let mut actions = vec![];
            let mut text = String::new();
            let mut highlights = vec![];
            let mut badges = vec![];
            let mut originals = vec![];
            for (range, style) in &line.spans {
                let start = text.len();
                let mut h = style.highlight;
                if style.spoiler && !self.rich.shown.contains(&(id, i, range.start)) {
                    text.push_str(self.i18n.t(151));
                    h = HighlightStyle {
                        background_color: Some(pal.attachment_bg.into()),
                        color: Some(pal.attachment_text.into()),
                        ..Default::default()
                    };
                    actions.push((range.start, None));
                    ranges.push(start..text.len());
                } else {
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
                            .link_media(url.clone(), single.is_some(), false)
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
                        actions.push((range.start, Some(url.clone())));
                        ranges.push(start..text.len());
                    }
                }
                highlights.push((start..text.len(), h));
            }
            let selection = self.chat.selection.range(id, i, text.len());
            if !selection.is_empty()
                && text.is_char_boundary(selection.start)
                && text.is_char_boundary(selection.end)
            {
                let mut styled = Vec::new();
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
                                background_color: Some(pal.accent.into()),
                                color: Some(pal.accent_text.into()),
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
                .when(first.code, |el| {
                    el.font_family("monospace")
                        .bg(pal.attachment_bg)
                        .text_color(pal.attachment_text)
                        .rounded(px(8.))
                        .p(px(8.))
                });
            if ranges.is_empty() {
                body = body.child(block.child(styled));
            } else {
                let this = cx.weak_entity();
                body = body.child(block.child(
                    InteractiveText::new(SharedString::from(key), styled).on_click(
                        ranges,
                        move |index, _, cx| {
                            if this
                                .upgrade()
                                .is_none_or(|app| app.read(cx).chat.selected().is_some())
                            {
                                return;
                            }
                            let (start, action) = &actions[index];
                            if let Some(link) = action {
                                cx.open_url(link.as_str());
                            } else {
                                let _ = this.update(cx, |app, cx| {
                                    app.rich.shown.insert((id, i, *start));
                                    cx.notify();
                                });
                            }
                        },
                    ),
                ));
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inert_html_and_markdown() {
        let lines = parse(
            "**hello** <i>мир</i> [click](javascript:alert)\n\n<script>bad()</script>\n\n<iframe src='https://invalid'>bad</iframe>\n\n<img onerror='bad' src='file:///x'>",
        );
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "hello мир click");
        assert!(lines[0].spans.iter().all(|(_, s)| s.link.is_none()));
        assert!(
            lines[0]
                .spans
                .iter()
                .any(|(_, s)| s.highlight.font_style.is_some())
        );
        assert!(
            lines[0]
                .spans
                .iter()
                .any(|(_, s)| s.highlight.font_weight.is_some())
        );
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
            "<a href='https://example.org'>https://example.org</a>",
            "www.a.org [ссылка](https://b.org)",
            "||https://example.org||",
            "`https://example.org`",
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
            "# Привет\n\n> ||hidden||\n\n- [x] ok\n\n[a](https://example.org)\n\n![photo](https://example.org/a.png)\n\n|a|b|\n|-|-|\n|1|2|\n\n```rust\nlet a=1;\n```",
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
        assert!(
            lines
                .iter()
                .flat_map(|l| &l.spans)
                .any(|(_, s)| s.spoiler && s.quote)
        );
        assert!(lines.last().unwrap().spans.len() > 1);
    }
}
