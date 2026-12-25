//! Link cards use the same unauthenticated, public-only transport as external images.
use std::{cell::RefCell, collections::HashMap, sync::Arc, time::Duration};

use gpui::prelude::FluentBuilder;
use gpui::{
    Bounds, Context, Div, InteractiveElement, ObjectFit, ParentElement, RenderImage, Rgba,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, TextLayout, canvas, div, fill,
    img, point, px, size,
};
use scraper::Html;
use tokio::{sync::oneshot, time::timeout};
use url::Url;

use crate::{
    app::SeikaApp,
    preview::{Preview, decode_image, external, web_url},
};

fn youtube_host(host: &str) -> bool {
    matches!(
        host,
        "youtube.com"
            | "www.youtube.com"
            | "m.youtube.com"
            | "music.youtube.com"
            | "youtu.be"
            | "www.youtu.be"
    )
}

fn youtube(url: &Url) -> bool {
    url.host_str().is_some_and(youtube_host)
}

pub(crate) fn plain_url(raw: &str) -> Option<Url> {
    let host = raw.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    if host.starts_with("www.") || youtube_host(&host) {
        web_url(&format!("https://{raw}"))
    } else {
        web_url(raw)
    }
}

pub(crate) fn label(raw: &str, url: &Url) -> String {
    if youtube(url) {
        return "YouTube".into();
    }
    let host = url.host_str().unwrap_or_default();
    let original = raw
        .split_once("://")
        .map_or(raw, |(_, rest)| rest)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    let original = original
        .get(..host.len())
        .filter(|s| s.eq_ignore_ascii_case(host))
        .unwrap_or(host);
    if host.starts_with("www.") && host.len() > 4 {
        original[4..].to_owned()
    } else {
        original.to_owned()
    }
}

fn thumbnail(url: &Url) -> Option<Url> {
    if !youtube(url) {
        return None;
    }
    let mut path = url.path_segments()?;
    let first = path.next()?;
    let id = if matches!(url.host_str(), Some("youtu.be" | "www.youtu.be")) {
        first.to_owned()
    } else if first == "watch" {
        url.query_pairs().find(|(k, _)| k == "v")?.1.into_owned()
    } else if matches!(first, "shorts" | "live" | "embed") {
        path.next()?.to_owned()
    } else {
        return None;
    };
    if id.len() != 11
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    web_url(&format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"))
}

#[derive(Default)]
struct Metadata {
    image: Option<Url>,
    icon: Option<Url>,
}

fn metadata(base: &Url, html: &[u8]) -> Metadata {
    let doc = Html::parse_document(&String::from_utf8_lossy(html));
    let resolve =
        |value: &str| web_url(base.join(value.trim()).ok()?.as_str()).filter(|url| url != base);
    let mut meta = Metadata::default();
    let mut fallback = None;
    for el in doc.root_element().descendent_elements() {
        match el.value().name() {
            "meta" => {
                let key = el
                    .attr("property")
                    .or_else(|| el.attr("name"))
                    .unwrap_or_default();
                let src = || el.attr("content").and_then(resolve);
                match key.to_ascii_lowercase().as_str() {
                    "og:image" | "og:image:url" | "og:image:secure_url" if meta.image.is_none() => {
                        meta.image = src()
                    }
                    "twitter:image" | "twitter:image:src" if fallback.is_none() => fallback = src(),
                    _ => {}
                }
            }
            "link" => {
                let Some(href) = el.attr("href") else {
                    continue;
                };
                for rel in el.attr("rel").unwrap_or_default().split_ascii_whitespace() {
                    match rel.to_ascii_lowercase().as_str() {
                        "icon" | "apple-touch-icon"
                            if meta.icon.is_none() && !href.ends_with(".svg") =>
                        {
                            meta.icon = resolve(href)
                        }
                        "image_src" if fallback.is_none() => fallback = resolve(href),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    meta.image = meta.image.or(fallback);
    meta
}

async fn read(mut response: reqwest::Response, limit: usize, head: bool) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        let n = chunk.len().min(limit - bytes.len());
        let start = bytes.len().saturating_sub(6);
        bytes.extend_from_slice(&chunk[..n]);
        if head
            && (bytes.len() == limit
                || bytes[start..]
                    .windows(7)
                    .any(|s| s.eq_ignore_ascii_case(b"</head>")))
        {
            break;
        }
        if n < chunk.len() {
            return None;
        }
    }
    Some(bytes)
}

async fn picture(url: Url, icon: bool) -> Option<Preview> {
    let limit = if icon { 512 * 1024 } else { 8 * 1024 * 1024 };
    let key = url.as_str().to_owned();
    let cached_key = key.clone();
    if let Ok(Some(bytes)) =
        tokio::task::spawn_blocking(move || crate::cache::read("external", &cached_key, limit))
            .await
    {
        return tokio::task::spawn_blocking(move || decode_image(bytes, false, icon))
            .await
            .ok()?;
    }
    decode_response_cached(external(url).await?, icon, Some(key)).await
}
async fn decode_response(response: reqwest::Response, icon: bool) -> Option<Preview> {
    let key = response.url().as_str().to_owned();
    decode_response_cached(response, icon, Some(key)).await
}
async fn decode_response_cached(
    response: reqwest::Response,
    icon: bool,
    cache_key: Option<String>,
) -> Option<Preview> {
    let bytes = read(
        response,
        if icon { 512 * 1024 } else { 8 * 1024 * 1024 },
        false,
    )
    .await?;
    if let Some(key) = cache_key
        && !bytes.is_empty()
    {
        let copy = bytes.clone();
        let _ =
            tokio::task::spawn_blocking(move || crate::cache::write("external", &key, &copy)).await;
    }
    tokio::task::spawn_blocking(move || decode_image(bytes, false, icon))
        .await
        .ok()?
}

async fn page(url: Url) -> Option<(Option<Preview>, Option<Url>)> {
    if let Some(image) = thumbnail(&url) {
        return Some((picture(image, false).await, None));
    }
    let response = external(url).await?;
    let base = response.url().clone();
    let mime = response
        .headers()
        .get("content-type")?
        .to_str()
        .ok()?
        .split(';')
        .next()?
        .trim()
        .to_ascii_lowercase();
    if mime.starts_with("image/") {
        return Some((decode_response(response, false).await, None));
    }
    if !matches!(mime.as_str(), "text/html" | "application/xhtml+xml") {
        return None;
    }
    let bytes = read(response, 256 * 1024, true).await?;
    let meta = tokio::task::spawn_blocking(move || metadata(&base, &bytes))
        .await
        .ok()?;
    let image = match meta.image {
        Some(url) => picture(url, false).await,
        None => None,
    };
    Some((image, meta.icon))
}

#[derive(Default, Clone)]
pub(crate) struct Media {
    pub image: Option<Preview>,
    pub icon: Option<Arc<RenderImage>>,
}

async fn load(url: Url, single: bool) -> Media {
    let (image, icon_url) = if single {
        timeout(Duration::from_secs(12), page(url.clone()))
            .await
            .ok()
            .flatten()
            .unwrap_or_default()
    } else {
        (None, None)
    };
    let icon = async {
        if let Some(src) = icon_url
            && let Some(data) = picture(src, true).await
        {
            return Some(data.0);
        }
        let home = if youtube(&url) {
            web_url("https://www.youtube.com/favicon.ico")?
        } else {
            url.join("/favicon.ico").ok()?
        };
        Some(picture(home, true).await?.0)
    };
    Media {
        image,
        icon: timeout(Duration::from_secs(4), icon).await.ok().flatten(),
    }
}

enum State {
    Loading(oneshot::Receiver<Media>),
    Ready(Media),
}
#[derive(Default)]
pub(crate) struct Cards(RefCell<HashMap<(Url, bool), State>>);
impl Cards {
    pub fn clear(&mut self, retired: &mut Vec<Arc<RenderImage>>) {
        for (_, state) in self.0.get_mut().drain() {
            if let State::Ready(data) = state {
                retired.extend(data.image.map(|v| v.0));
                retired.extend(data.icon);
            }
        }
    }
    pub fn poll(&mut self) -> bool {
        let mut dirty = false;
        for state in self.0.get_mut().values_mut() {
            if let State::Loading(rx) = state {
                *state = match rx.try_recv() {
                    Ok(data) => State::Ready(data),
                    Err(oneshot::error::TryRecvError::Empty) => continue,
                    Err(_) => State::Ready(Media::default()),
                };
                dirty = true;
            }
        }
        dirty
    }
}
impl SeikaApp {
    // None means no consent. Loading and unavailable images leave the domain visible.
    pub(crate) fn link_media(&self, mut url: Url, single: bool, manual: bool) -> Option<Media> {
        static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
        url.set_fragment(None);
        if !single {
            url = url.join("/").ok()?;
        }
        let key = (url.clone(), single);
        let mut cards = self.previews.links.0.borrow_mut();
        if let Some(state) = cards.get(&key) {
            return Some(match state {
                State::Ready(data) => data.clone(),
                _ => Media::default(),
            });
        }
        if !manual && !self.config.external_images {
            return None;
        }
        if cards.len() >= 128 {
            return Some(Media::default());
        }
        let (mut tx, rx) = oneshot::channel();
        cards.insert(key, State::Loading(rx));
        self.rt.spawn(async move {
            let job = async {
                let _permit = LIMIT.acquire().await.ok()?;
                Some(load(url, single).await)
            };
            tokio::select! {
                _ = tx.closed() => {},
                data = job => { if let Some(media) = data { let _ = tx.send(media); } }
            }
        });
        Some(Media::default())
    }
}

pub(crate) struct Badge {
    pub range: std::ops::Range<usize>,
    pub icon: Option<Arc<RenderImage>>,
}

// Paint in the shaped text line so the banner does not change its height or selection offsets.
pub(crate) fn badges(
    block: Div,
    layout: TextLayout,
    badges: Vec<Badge>,
    bg: Rgba,
    font: f32,
) -> Div {
    if badges.is_empty() {
        return block;
    }
    block.relative().child(
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let line = layout.line_height();
                for badge in badges {
                    let Some(mut start) = layout.position_for_index(badge.range.start) else {
                        continue;
                    };
                    let Some(end) = layout.position_for_index(badge.range.end) else {
                        continue;
                    };
                    let Some(next) =
                        layout.position_for_index(badge.range.start + '\u{a0}'.len_utf8())
                    else {
                        continue;
                    };
                    if next.y > start.y {
                        start = point(layout.bounds().left(), next.y);
                    }
                    let mut y = start.y;
                    while y <= end.y {
                        let left = if y == start.y {
                            start.x
                        } else {
                            layout.bounds().left()
                        };
                        let right = if y == end.y {
                            end.x
                        } else {
                            layout.bounds().right()
                        };
                        let rect =
                            Bounds::new(point(left, y + px(1.)), size(right - left, line - px(2.)));
                        if right > left {
                            window.paint_quad(fill(rect, bg).corner_radii(px(6.)));
                        }
                        y += line;
                    }
                    if let Some(icon) = badge.icon {
                        let side = px(font).min(line - px(3.));
                        let rect = Bounds::new(
                            point(next.x, next.y + (line - side) * 0.5),
                            size(side, side),
                        );
                        let _ = window.paint_image(rect, rect, px(3.).into(), icon, 0, false);
                    }
                }
            },
        )
        .absolute()
        .inset_0(),
    )
}

impl SeikaApp {
    pub(crate) fn link_card(
        &self,
        id: uuid::Uuid,
        url: Url,
        domain: Option<String>,
        bg: Rgba,
        fg: Rgba,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let media = self.link_media(url.clone(), true, false);
        let mut card = div()
            .flex()
            .flex_col()
            .rounded(px(9.))
            .overflow_hidden()
            .max_w_full()
            .text_color(fg);
        let mut has_image = false;
        if let Some((image, w, h)) = media.as_ref().and_then(|v| v.image.clone()) {
            has_image = true;
            let target = url.clone();
            card = card.child(
                div()
                    .id(SharedString::from(format!("web-image-{id}")))
                    .w(px(w))
                    .h(px(h))
                    .max_w_full()
                    .cursor_pointer()
                    .child(
                        img(image)
                            .absolute()
                            .inset_0()
                            .size_full()
                            .rounded_t(px(8.))
                            .when(domain.is_none(), |el| el.rounded_b(px(8.)))
                            .object_fit(ObjectFit::Contain),
                    )
                    .on_click(move |_, _, cx| cx.open_url(target.as_str())),
            );
        }
        if let Some(label) = domain {
            let target = url.clone();
            let mut bar = div()
                .id(SharedString::from(format!("web-link-{id}")))
                .flex()
                .items_center()
                .gap(px(7.))
                .px(px(10.))
                .py(px(5.))
                .rounded_b(px(8.))
                .when(!has_image, |d| d.rounded_t(px(8.)))
                .bg(bg)
                .hover(move |d| d.bg(bg.opacity(0.85)))
                .cursor_pointer()
                .on_click(move |_, _, cx| cx.open_url(target.as_str()));
            if let Some(icon) = media.as_ref().and_then(|v| v.icon.clone()) {
                bar = bar.child(img(icon).size(px(16.)).flex_shrink_0().rounded(px(3.)));
            }
            card = card.child(bar.child(div().flex_1().child(label)).child("↗"));
        } else if media.is_some() && !has_image {
            return None;
        }
        if media.is_none() {
            card = card.child(
                div()
                    .id(SharedString::from(format!("web-load-{id}")))
                    .cursor_pointer()
                    .px(px(10.))
                    .py(px(4.))
                    .underline()
                    .child(self.i18n.t(314).to_owned())
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.link_media(url.clone(), true, true);
                        cx.notify();
                    })),
            );
        }
        Some(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels_use_the_actual_host_and_preserve_its_case() {
        for (raw, expected) in [
            ("https://WwW.GitHub.com:443/a", "GitHub.com"),
            ("www.Example.ORG/a?id=5", "Example.ORG"),
            (
                "https://youtube.com.example.org/watch?v=7lCDEYXw3mM",
                "youtube.com.example.org",
            ),
            ("https://notyoutube.com", "notyoutube.com"),
            (
                "https://www.Example.org/?next=https://youtube.com",
                "Example.org",
            ),
        ] {
            let url = plain_url(raw).unwrap();
            assert_eq!(label(raw, &url), expected);
            assert!(thumbnail(&url).is_none());
        }
        assert!(plain_url("https://youtube.com@example.org/a").is_none());
        assert!(plain_url("youtu.be.other.org/a").is_none());
    }
    #[test]
    fn youtube_formats_extract_only_the_video_id() {
        for raw in [
            "https://www.youtube.com/watch?list=z&v=7lCDEYXw3mM&t=18",
            "youtube.com/shorts/7lCDEYXw3mM",
            "https://m.youtube.com/live/7lCDEYXw3mM?feature=shared",
            "youtu.be/7lCDEYXw3mM?t=5",
            "https://YouTube.com/embed/7lCDEYXw3mM",
        ] {
            let url = plain_url(raw).unwrap();
            assert_eq!(label(raw, &url), "YouTube");
            assert_eq!(
                thumbnail(&url).unwrap().as_str(),
                "https://i.ytimg.com/vi/7lCDEYXw3mM/mqdefault.jpg"
            );
        }
        for raw in [
            "https://youtube.com/watch?v=abc",
            "https://youtu.be/7lCDEYXw%2F",
            "https://youtube.com/@channel",
        ] {
            assert!(thumbnail(&plain_url(raw).unwrap()).is_none());
        }
    }
    #[test]
    fn page_images_resolve_relative_to_final_url_and_prefer_open_graph() {
        let base = web_url("https://example.org/a/b").unwrap();
        let data = metadata(
            &base,
            br#"<head>
            <meta name="twitter:image" content="fallback.jpg">
            <link rel="shortcut icon" href="/icon.ico">
            <meta property="og:image" content="../cover.png?a=1&amp;b=2"></head>"#,
        );
        assert_eq!(
            data.image.unwrap().as_str(),
            "https://example.org/cover.png?a=1&b=2"
        );
        assert_eq!(data.icon.unwrap().as_str(), "https://example.org/icon.ico");
        let data = metadata(
            &base,
            br#"<link rel="icon" href="data:text/html,x">
            <meta property="og:image" content="file:///private">
            <meta name="twitter:image:src" content="photo.jpg">"#,
        );
        assert!(data.icon.is_none());
        assert_eq!(
            data.image.unwrap().as_str(),
            "https://example.org/a/photo.jpg"
        );
    }
}
