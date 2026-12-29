//! Inline previews. Never pass an arbitrary URL to the authenticated API client.
use std::{cell::RefCell, collections::HashMap, net::IpAddr, sync::Arc, time::Duration};

use gpui::{
    Context, Div, InteractiveElement, ObjectFit, ParentElement, RenderImage, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, div, img, px,
};
use seika_core::client::SeikaClient;
use seika_core::models::ChatMessage;
use tokio::sync::oneshot;
use url::Url;
use uuid::Uuid;

use crate::app::SeikaApp;

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
pub(crate) enum Source {
    File(Uuid),
    Local(std::path::PathBuf),
    External(Url),
}

pub(crate) fn web_url(src: &str) -> Option<Url> {
    let url = Url::parse(src).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

fn public_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            let [a, b, ..] = v.octets();
            !v.is_private()
                && !v.is_loopback()
                && !v.is_link_local()
                && !v.is_documentation()
                && a != 0
                && a < 224
                && !(a == 100 && (64..128).contains(&b))
                && !(a == 198 && (18..20).contains(&b))
                && !(a == 192 && b == 0)
        }
        IpAddr::V6(v) => {
            let [a, b, ..] = v.segments();
            (0x2000..0x4000).contains(&a)
                && a != 0x2002
                && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
        }
    }
}

pub(crate) async fn external(mut url: Url) -> Option<reqwest::Response> {
    // Resolve and pin every hop, including redirects. No cookies, proxy, referer or authorization.
    for _ in 0..5 {
        let host = url.host()?;
        let port = url.port_or_known_default()?;
        let ips: Vec<_> = match host {
            url::Host::Ipv4(v) => vec![(IpAddr::V4(v), port).into()],
            url::Host::Ipv6(v) => vec![(IpAddr::V6(v), port).into()],
            url::Host::Domain(name) => tokio::net::lookup_host((name, port)).await.ok()?.collect(),
        };
        if ips.is_empty() || ips.iter().any(|a| !public_ip(a.ip())) {
            return None;
        }
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .resolve_to_addrs(url.host_str()?, &ips)
            .build()
            .ok()?;
        let response = http.get(url.clone()).send().await.ok()?;
        if response.status().is_success() {
            return Some(response);
        }
        if !response.status().is_redirection() {
            return None;
        }
        url = web_url(
            url.join(response.headers().get("location")?.to_str().ok()?)
                .ok()?
                .as_str(),
        )?;
    }
    None
}

fn cache_slot(source: &Source) -> Option<(&'static str, String)> {
    match source {
        Source::File(id) => Some(("files", id.to_string())),
        Source::External(url) => Some(("external", url.as_str().to_owned())),
        Source::Local(_) => None,
    }
}

fn display_size(w: u32, h: u32) -> (f32, f32) {
    let scale = (w as f32 / 440.).max(h as f32 / 300.).max(1.);
    (w as f32 / scale, h as f32 / scale)
}

pub(crate) fn poster(msg: &ChatMessage) -> Option<Source> {
    msg.image_file.map(Source::File).or_else(|| {
        msg.image_url
            .as_deref()
            .and_then(|url| web_url(url.trim()))
            .map(Source::External)
    })
}

pub(crate) async fn initial_sizes(
    rows: &[ChatMessage],
    anchor: Option<Uuid>,
    external: bool,
) -> HashMap<Source, (f32, f32)> {
    // Limit disk work to the vicinity of the restored viewport, even with a long history.
    const VISIBLE_ROWS: usize = 18;
    const MAX_HEADERS: usize = 24;
    let start = anchor.map_or_else(
        || rows.len().saturating_sub(VISIBLE_ROWS),
        |id| rows.partition_point(|m| m.id < id).saturating_sub(1),
    );
    let sources = rows
        .iter()
        .skip(start)
        .take(VISIBLE_ROWS)
        .flat_map(|msg| {
            let poster = poster(msg).filter(|s| external || !matches!(s, Source::External(_)));
            poster.into_iter().chain(
                msg.attachments
                    .iter()
                    .filter(|file| {
                        file.content_type.starts_with("image/")
                            || crate::app::chat::is_photo(&file.filename)
                    })
                    .map(|file| Source::File(file.id)),
            )
        })
        .take(MAX_HEADERS)
        .collect::<Vec<_>>();
    if sources.is_empty() {
        return HashMap::new();
    }
    tokio::task::spawn_blocking(move || cached_sizes(sources))
        .await
        .unwrap_or_default()
}

fn cached_sizes(sources: Vec<Source>) -> HashMap<Source, (f32, f32)> {
    sources
        .into_iter()
        .filter_map(|source| {
            let (bucket, key) = cache_slot(&source)?;
            let (w @ 1..=8192, h @ 1..=8192) = crate::cache::image_dimensions(bucket, &key)? else {
                return None;
            };
            Some((source, display_size(w, h)))
        })
        .collect()
}

async fn fetch(source: Source, client: Option<SeikaClient>) -> Option<Vec<u8>> {
    const MAX: usize = 16 * 1024 * 1024;
    let cache_slot = cache_slot(&source);
    if let Some((bucket, key)) = &cache_slot {
        let bucket = *bucket;
        let key = key.clone();
        if let Ok(Some(cached)) =
            tokio::task::spawn_blocking(move || crate::cache::read(bucket, &key, MAX)).await
        {
            return Some(cached);
        }
    }
    let mut response = match source {
        Source::Local(path) => {
            if tokio::fs::metadata(&path).await.ok()?.len() > MAX as u64 {
                return None;
            }
            return tokio::fs::read(path).await.ok();
        }
        Source::File(id) => client?.preview_file(id).await.ok()?,
        Source::External(url) => external(url).await?,
    };
    if response
        .content_length()
        .is_some_and(|len| len > MAX as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > MAX {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    if let Some((bucket, key)) = cache_slot
        && !bytes.is_empty()
    {
        let copy = bytes.clone();
        let _ = tokio::task::spawn_blocking(move || crate::cache::write(bucket, &key, &copy)).await;
    }
    Some(bytes)
}

pub(crate) type Preview = (Arc<RenderImage>, f32, f32);
fn decode(bytes: Vec<u8>, full: bool) -> Option<Preview> {
    decode_image(bytes, full, false)
}
pub(crate) fn decode_image(bytes: Vec<u8>, full: bool, icon: bool) -> Option<Preview> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format()?,
        image::ImageFormat::Png
            | image::ImageFormat::Jpeg
            | image::ImageFormat::WebP
            | image::ImageFormat::Gif
    ) && !(icon && reader.format()? == image::ImageFormat::Ico)
    {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let (w, h) = display_size(picture.width(), picture.height());
    let mut rgba = if icon {
        picture.thumbnail(48, 48).to_rgba8()
    } else if !full && (picture.width() > 440 || picture.height() > 300) {
        picture.thumbnail(660, 450).to_rgba8()
    } else {
        picture.into_rgba8()
    };
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some((
        Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(
            rgba
        )])),
        w,
        h,
    ))
}

enum State {
    Loading(oneshot::Receiver<Option<Preview>>),
    Ready(Preview),
    Failed,
}
#[derive(Default)]
pub(crate) struct Previews {
    images: RefCell<HashMap<Source, State>>,
    pub links: crate::links::Cards,
}
impl Previews {
    pub fn clear(&mut self, retired: &mut Vec<Arc<RenderImage>>) {
        self.links.clear(retired);
        for (_, state) in self.images.get_mut().drain() {
            if let State::Ready((img, ..)) = state {
                retired.push(img);
            }
        }
    }
    pub fn trim(&mut self, max_entries: usize, retired: &mut Vec<Arc<RenderImage>>) {
        if self.images.get_mut().len() > max_entries {
            self.clear(retired);
        }
    }
    pub fn poll(&mut self) -> bool {
        let mut dirty = self.links.poll();
        for state in self.images.get_mut().values_mut() {
            if let State::Loading(rx) = state {
                *state = match rx.try_recv() {
                    Ok(Some(data)) => State::Ready(data),
                    Err(oneshot::error::TryRecvError::Empty) => continue,
                    _ => State::Failed,
                };
                dirty = true;
            }
        }
        dirty
    }
}

impl SeikaApp {
    fn fetch_preview(&self, key: Source) {
        static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
        let mut cache = self.previews.images.borrow_mut();
        if cache.contains_key(&key) || cache.len() >= 128 {
            return;
        }
        let (mut tx, rx) = oneshot::channel();
        cache.insert(key.clone(), State::Loading(rx));
        let client = match key {
            Source::File(_) => self.client.clone(),
            Source::External(_) | Source::Local(_) => None,
        };
        self.rt.spawn(async move {
            let job = async {
                let _permit = LIMIT.acquire().await.ok()?;
                let bytes = tokio::time::timeout(Duration::from_secs(20), fetch(key, client))
                    .await
                    .ok()??;
                tokio::task::spawn_blocking(move || decode(bytes, false))
                    .await
                    .ok()?
            };
            tokio::select! {_ = tx.closed()=>{},result=job=>{let _=tx.send(result);}}
        });
    }

    pub(crate) fn image_loading(&self, source: &Source) -> bool {
        matches!(
            self.previews.images.borrow().get(source),
            Some(State::Loading(_))
        )
    }

    pub(crate) fn image_ready(&self, source: Source) -> Option<Preview> {
        self.fetch_preview(source.clone());
        match self.previews.images.borrow().get(&source) {
            Some(State::Ready(data)) => Some(data.clone()),
            _ => None,
        }
    }

    pub(crate) fn reserved_preview(&self, source: &Source, attachment: bool) -> Option<Div> {
        let &(w, h) = self.chat.preview_sizes.get(source)?;
        let (w, h, _) = self.preview_frame(w, h);
        let (w, h) = if attachment {
            (w.max(126.), h.max(56.))
        } else {
            (w, h)
        };
        Some(
            div()
                .w(px(w))
                .max_w_full()
                .max_h(px(h))
                .aspect_ratio(w / h)
                .rounded(px(14.))
                .bg(rgba(0x8080801c))
                .flex()
                .items_center()
                .justify_center()
                .child("…"),
        )
    }

    pub(crate) fn preview_frame(&self, width: f32, height: f32) -> (f32, f32, ObjectFit) {
        if width >= 360. && width >= 1.4 * height {
            (
                (self.chat_width() * 0.6).clamp(380., 530.),
                230.,
                ObjectFit::Cover,
            )
        } else {
            (width, height, ObjectFit::Contain)
        }
    }

    pub(crate) fn preview(
        &self,
        key: Source,
        id: String,
        alt: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let automatic = !matches!(key, Source::External(_)) || self.config.external_images;
        if automatic {
            self.fetch_preview(key.clone());
        }
        let cache = self.previews.images.borrow();
        match cache.get(&key) {
            Some(State::Ready((data, w, h))) => {
                let (width, height, fit) = self.preview_frame(*w, *h);
                div()
                    .w(px(width))
                    .max_w_full()
                    .max_h(px(height))
                    .aspect_ratio(width / height)
                    .overflow_hidden()
                    .cursor_pointer()
                    .child(
                        img(data.clone())
                            .absolute()
                            .inset_0()
                            .size_full()
                            .rounded(px(14.))
                            .object_fit(fit),
                    )
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |app, _, _, cx| {
                            app.open_photos(vec![key.clone()], key.clone());
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
            }
            Some(State::Loading(_)) => self
                .reserved_preview(&key, false)
                .unwrap_or_else(|| div().child("…")),
            None if !automatic && cache.len() < 128 => div().child(
                div()
                    .id(SharedString::from(id))
                    .cursor_pointer()
                    .underline()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.fetch_preview(key.clone());
                        cx.notify();
                    }))
                    .child(format!("{} {alt}", self.i18n.t(147))),
            ),
            _ => div().child(format!("[SEIKA-DESK-2007] {} {alt}", self.i18n.t(148))),
        }
    }
}

use gpui::{
    MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollEvent, Window, point, rgb,
    rgba,
};

pub(crate) struct Gallery {
    items: Vec<Source>,
    index: usize,
    state: State,
    zoom: f32,
    offset: Point<Pixels>,
    pub drag: Option<Point<Pixels>>,
}
impl SeikaApp {
    pub(crate) fn close_photo(&mut self) {
        self.photo_motion = Default::default();
        if let Some(Gallery {
            state: State::Ready((img, ..)),
            ..
        }) = self.chat.gallery.take()
        {
            self.retired_images.push(img);
        }
    }
    pub(crate) fn open_photos(&mut self, items: Vec<Source>, key: Source) {
        self.close_photo();
        let Some(index) = items.iter().position(|k| k == &key) else {
            return;
        };
        let (mut tx, rx) = oneshot::channel();
        let client = matches!(key, Source::File(_))
            .then(|| self.client.clone())
            .flatten();
        self.rt.spawn(async move {
            let job = async {
                let bytes = tokio::time::timeout(Duration::from_secs(30), fetch(key, client))
                    .await
                    .ok()??;
                tokio::task::spawn_blocking(move || decode(bytes, true))
                    .await
                    .ok()?
            };
            tokio::select! {_=tx.closed()=>{},data=job=>{let _=tx.send(data);}}
        });
        self.photo_motion.open();
        self.chat.gallery = Some(Gallery {
            items,
            index,
            state: State::Loading(rx),
            zoom: 1.,
            offset: Point::default(),
            drag: None,
        });
    }
    pub(crate) fn next_photo(&mut self, forward: bool) {
        if let Some(g) = &self.chat.gallery
            && g.items.len() > 1
        {
            let n = g.items.len();
            let index = (g.index + if forward { 1 } else { n - 1 }) % n;
            self.open_photos(g.items.clone(), g.items[index].clone());
        }
    }
    pub(crate) fn poll_gallery(&mut self) -> bool {
        if let Some(g) = &mut self.chat.gallery
            && let State::Loading(rx) = &mut g.state
        {
            g.state = match rx.try_recv() {
                Ok(Some(img)) => State::Ready(img),
                Err(oneshot::error::TryRecvError::Empty) => return false,
                _ => State::Failed,
            };
            return true;
        }
        false
    }
    pub(crate) fn drag_photo(&mut self, ev: &MouseMoveEvent) -> bool {
        let Some(g) = &mut self.chat.gallery else {
            return false;
        };
        if let Some(p) = g.drag
            && ev.pressed_button == Some(MouseButton::Left)
        {
            g.offset += ev.position - p;
            g.drag = Some(ev.position);
        }
        true
    }

    pub(crate) fn gallery_overlay(&self, cx: &mut Context<Self>) -> Div {
        let Some(g) = &self.chat.gallery else {
            return div();
        };
        let (scale, reveal) = self.photo_motion.frame();
        let mut layer = div()
            .opacity(reveal)
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x08090bf0))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(0xffffff))
            .on_scroll(cx.listener(|app, ev: &ScrollEvent, w: &mut Window, cx| {
                if let Some(g) = &mut app.chat.gallery {
                    let dy: f32 = ev.delta.pixel_delta(px(28.)).y.into();
                    let zoom = (g.zoom * (dy * 0.006).exp()).clamp(0.25, 12.);
                    let size = w.viewport_size();
                    let cursor = ev.position - point(size.width / 2., size.height / 2.);
                    let ratio = zoom / g.zoom;
                    let delta = cursor - g.offset;
                    g.offset = cursor - point(delta.x * ratio, delta.y * ratio);
                    g.zoom = zoom;
                    if zoom <= 1. {
                        g.offset = Point::default();
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, e: &MouseDownEvent, _, cx| {
                    if let Some(g) = &mut app.chat.gallery {
                        g.drag = Some(e.position);
                    }
                    cx.stop_propagation();
                }),
            );
        layer = match &g.state {
            State::Loading(_) => layer.child("…"),
            State::Failed => layer.child(format!("[SEIKA-DESK-5009] {}", self.i18n.t(301))),
            State::Ready((data, ..)) => layer.child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .left(g.offset.x)
                    .top(g.offset.y)
                    .w(gpui::relative(g.zoom * scale))
                    .h(gpui::relative(g.zoom * scale))
                    .child(
                        img(data.clone())
                            .absolute()
                            .inset_0()
                            .size_full()
                            .object_fit(ObjectFit::Contain),
                    ),
            ),
        };
        for (i, symbol) in ["‹", "›", "×"].into_iter().enumerate() {
            if i < 2 && g.items.len() < 2 {
                continue;
            }
            let mut btn = div()
                .id(("photo-action", i))
                .absolute()
                .size(px(42.))
                .rounded_full()
                .bg(rgba(0x24252bce))
                .aria_label(self.i18n.t(308 + i as u32).to_string())
                .text_size(px(29.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|b| b.bg(rgb(0x484950)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, _, _, cx| {
                        if i == 2 {
                            app.photo_motion.close();
                        } else {
                            app.next_photo(i == 1);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(symbol);
            btn = if i == 0 {
                btn.left(px(16.))
            } else {
                btn.right(px(16.))
            };
            if i == 2 {
                btn = btn.top(px(16.));
            }
            layer = layer.child(btn);
        }
        layer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reserve_the_decoded_photo_size_without_upscaling() {
        assert_eq!(display_size(64, 32), (64., 32.));
        assert_eq!(display_size(880, 480), (440., 240.));
        assert_eq!(display_size(320, 600), (160., 300.));
    }

    #[test]
    fn restrict_untrusted_sources() {
        for value in [
            "javascript:alert(1)",
            "data:text/html,test",
            "file:///etc/hosts",
            "https://user:pass@example.org",
            "//host",
        ] {
            assert!(web_url(value).is_none());
        }
        for address in [
            "127.0.0.1",
            "169.254.169.254",
            "10.1.1.1",
            "::1",
            "::ffff:192.168.1.2",
            "fe80::1",
        ] {
            assert!(!public_ip(address.parse().unwrap()));
        }
        assert!(public_ip("1.1.1.1".parse().unwrap()));
        assert!(web_url("https://example.org/a.png").is_some());
        assert!(decode(crate::APP_ICON_PNG.to_vec(), false).is_some());
    }
}
