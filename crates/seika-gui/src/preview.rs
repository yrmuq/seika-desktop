//! Inline previews. Never pass an arbitrary URL to the authenticated API client.
use std::{cell::RefCell, collections::HashMap, net::IpAddr, sync::Arc, time::Duration};

use gpui::{
    Context, Div, InteractiveElement, ObjectFit, ParentElement, RenderImage, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, div, img, px,
};
use seika_core::client::SeikaClient;
use tokio::sync::oneshot;
use url::Url;
use uuid::Uuid;

use crate::app::SeikaApp;

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
pub(crate) enum Source {
    File(Uuid),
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

async fn external(mut url: Url) -> Option<reqwest::Response> {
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

async fn fetch(source: Source, client: Option<SeikaClient>) -> Option<Vec<u8>> {
    const MAX: usize = 16 * 1024 * 1024;
    let mut response = match source {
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
    Some(bytes)
}

type Preview = (Arc<RenderImage>, f32, f32);
fn decode(bytes: Vec<u8>) -> Option<Preview> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format()?,
        image::ImageFormat::Png
            | image::ImageFormat::Jpeg
            | image::ImageFormat::WebP
            | image::ImageFormat::Gif
    ) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let scale = (picture.width() as f32 / 440.)
        .max(picture.height() as f32 / 300.)
        .max(1.);
    let (w, h) = (
        picture.width() as f32 / scale,
        picture.height() as f32 / scale,
    );
    let mut rgba = if scale > 1. {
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
pub(crate) struct Previews(RefCell<HashMap<Source, State>>);
impl Previews {
    pub fn clear(&mut self, retired: &mut Vec<Arc<RenderImage>>) {
        for (_, state) in self.0.get_mut().drain() {
            if let State::Ready((img, ..)) = state {
                retired.push(img);
            }
        }
    }
    pub fn poll(&mut self) -> bool {
        let mut dirty = false;
        for state in self.0.get_mut().values_mut() {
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
        let mut cache = self.previews.0.borrow_mut();
        if cache.contains_key(&key) || cache.len() >= 128 {
            return;
        }
        let (mut tx, rx) = oneshot::channel();
        cache.insert(key.clone(), State::Loading(rx));
        let client = match key {
            Source::File(_) => self.client.clone(),
            Source::External(_) => None,
        };
        self.rt.spawn(async move {
            let job = async {
                let _permit = LIMIT.acquire().await.ok()?;
                let bytes = tokio::time::timeout(Duration::from_secs(20), fetch(key, client))
                    .await
                    .ok()??;
                tokio::task::spawn_blocking(move || decode(bytes))
                    .await
                    .ok()?
            };
            tokio::select! {_ = tx.closed()=>{},result=job=>{let _=tx.send(result);}}
        });
    }

    pub(crate) fn preview(
        &self,
        key: Source,
        id: String,
        alt: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let automatic = matches!(key, Source::File(_)) || self.config.external_images;
        if automatic {
            self.fetch_preview(key.clone());
        }
        let cache = self.previews.0.borrow();
        match cache.get(&key) {
            Some(State::Ready((data, w, h))) => div()
                .w(px(*w))
                .max_w_full()
                .h(px(*h))
                .overflow_hidden()
                .child(img(data.clone()).size_full().object_fit(ObjectFit::Contain)),
            Some(State::Loading(_)) => div().child("…"),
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

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(decode(crate::APP_ICON_PNG.to_vec()).is_some());
    }
}
