//! A single capture source supplies both camera previews and the published track.
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub levels: [i16; 6],
    pub mirror: bool,
    pub aspect: u8,
    pub crop: [f32; 4],
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            levels: [0; 6],
            mirror: false,
            aspect: 0,
            crop: [0., 0., 1., 1.],
        }
    }
}
impl Settings {
    pub fn normalized(&self, width: u32, height: u32) -> [f32; 4] {
        let [x, y, w, h] = self.crop;
        let mut w = w.clamp(0.06, 1.);
        let mut h = h.clamp(0.06, 1.);
        let ratio = self.ratio(width, height);
        if ratio > 0. {
            w = w.min(ratio * h);
            h = w / ratio;
        }
        [x.clamp(0., 1. - w), y.clamp(0., 1. - h), w, h]
    }
    pub fn ratio(&self, width: u32, height: u32) -> f32 {
        let ratio = match self.aspect {
            1 => 16. / 9.,
            2 => 4. / 3.,
            3 => 1.,
            _ => 0.,
        };
        ratio * height.max(1) as f32 / width.max(1) as f32
    }
    pub fn fit(&mut self, width: u32, height: u32) {
        self.crop = [0., 0., 1., 1.];
        let [_, _, w, h] = self.normalized(width, height);
        self.crop = [(1. - w) / 2., (1. - h) / 2., w, h];
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub path: String,
}
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}
pub struct View {
    pub raw: Frame,
    pub output: Frame,
    pub seq: u64,
}
#[derive(Default)]
pub struct Feed {
    pub latest: Mutex<Option<Arc<View>>>,
    pub failed: std::sync::atomic::AtomicBool,
}
static CONFIG: Mutex<Option<(String, Settings)>> = Mutex::new(None);
pub fn select(path: &str, settings: Settings) {
    *CONFIG.lock().unwrap() = Some((path.to_owned(), settings));
}
#[cfg(not(feature = "livekit-rtc"))]
pub fn cameras() -> Vec<Device> {
    vec![]
}
#[cfg(not(feature = "livekit-rtc"))]
pub fn subscribe() -> Arc<Feed> {
    Arc::default()
}

#[cfg(feature = "livekit-rtc")]
pub use native::{cameras, subscribe};
#[cfg(feature = "livekit-rtc")]
mod native {
    use super::*;
    use image::RgbaImage;
    use std::sync::{
        Weak,
        atomic::{AtomicU64, Ordering},
    };
    use std::time::Duration;
    use v4l::{
        Device as Camera, FourCC, buffer::Type, io::traits::CaptureStream, prelude::MmapStream,
        video::Capture,
    };

    fn identity(node: &std::path::Path, name: &str) -> String {
        let base = node.join("device").canonicalize().unwrap_or_default();
        for dir in base.ancestors() {
            let value = |attr: &str| {
                std::fs::read_to_string(dir.join(attr))
                    .unwrap_or_default()
                    .trim()
                    .to_owned()
            };
            let vid = value("idVendor");
            if !vid.is_empty() {
                return format!("usb-{vid}-{}-{}", value("idProduct"), value("serial"));
            }
        }
        format!("camera-{name}")
    }

    pub fn cameras() -> Vec<Device> {
        let mut list = vec![];
        for entry in std::fs::read_dir("/sys/class/video4linux")
            .into_iter()
            .flatten()
            .flatten()
        {
            let node = entry.path();
            let path = format!("/dev/{}", entry.file_name().to_string_lossy());
            let Ok(device) = Camera::with_path(&path) else {
                continue;
            };
            let Ok(caps) = device.query_caps() else {
                continue;
            };
            if !caps
                .capabilities
                .contains(v4l::capability::Flags::VIDEO_CAPTURE)
            {
                continue;
            }
            if !device.enum_formats().is_ok_and(|f| {
                f.iter()
                    .any(|t| t.fourcc == FourCC::new(b"MJPG") || t.fourcc == FourCC::new(b"YUYV"))
            }) {
                continue;
            }
            let name = caps.card;
            list.push(Device {
                id: identity(&node, &name),
                name,
                path,
            });
        }
        list.sort_by(|a, b| a.path.cmp(&b.path));
        let mut seen = std::collections::HashMap::new();
        for item in &mut list {
            let n = seen.entry(item.id.clone()).or_insert(0);
            *n += 1;
            if *n > 1 {
                item.id.push_str(&format!("-{n}"));
                item.name.push_str(&format!(" ({n})"));
            }
        }
        list
    }

    static LIVE: Mutex<Weak<Feed>> = Mutex::new(Weak::new());
    static SEQ: AtomicU64 = AtomicU64::new(1);

    pub fn subscribe() -> Arc<Feed> {
        let mut live = LIVE.lock().unwrap();
        if let Some(feed) = live.upgrade() {
            return feed;
        }
        let feed = Arc::new(Feed::default());
        *live = Arc::downgrade(&feed);
        let watch = live.clone();
        std::thread::spawn(move || {
            while watch.strong_count() > 0 {
                let path = CONFIG
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|(p, _)| p.clone())
                    .unwrap_or_default();
                if path.is_empty() || capture(&path, &watch).is_err() {
                    if let Some(state) = watch.upgrade() {
                        state.failed.store(true, Ordering::Relaxed);
                        *state.latest.lock().unwrap() = None;
                    }
                    std::thread::sleep(Duration::from_millis(450));
                }
            }
        });
        feed
    }

    fn capture(path: &str, watch: &Weak<Feed>) -> std::io::Result<()> {
        let device = Camera::with_path(path)?;
        let mut fmt = device.format()?;
        fmt.width = 1280;
        fmt.height = 720;
        let fmt = [b"MJPG", b"YUYV"]
            .into_iter()
            .find_map(|code| {
                fmt.fourcc = FourCC::new(code);
                device
                    .set_format(&fmt)
                    .ok()
                    .filter(|v| v.fourcc == fmt.fourcc)
            })
            .ok_or_else(|| std::io::Error::other("Unsupported camera format"))?;
        let mut stream = MmapStream::with_buffers(&device, Type::VideoCapture, 4)?;
        stream.set_timeout(Duration::from_secs(2));
        while watch.strong_count() > 0 {
            let (bytes, _) = stream.next()?;
            let Some((selected, settings)) = CONFIG.lock().unwrap().clone() else {
                break;
            };
            if selected != path {
                break;
            }
            let mut pic = if fmt.fourcc == FourCC::new(b"MJPG") {
                let Ok(pic) = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
                else {
                    continue;
                };
                pic.to_rgba8()
            } else {
                let Some(frame) = RgbaImage::from_raw(
                    fmt.width,
                    fmt.height,
                    yuyv_to_rgba(bytes, fmt.width, fmt.height),
                ) else {
                    continue;
                };
                frame
            };
            let Some(feed) = watch.upgrade() else {
                break;
            };
            if settings.mirror {
                image::imageops::flip_horizontal_in_place(&mut pic);
            }
            let view = process(pic, settings);
            if CONFIG
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|(p, _)| p == path)
            {
                *feed.latest.lock().unwrap() = Some(Arc::new(view));
                feed.failed.store(false, Ordering::Relaxed);
            }
        }
        Ok(())
    }

    fn process(mut pic: RgbaImage, settings: Settings) -> View {
        let [brightness, contrast, saturation, hue, white, sharp] = settings
            .levels
            .map(|v| f32::from(v.clamp(-100, 100)) / 100.);
        if hue != 0. {
            image::imageops::colorops::huerotate_in_place(&mut pic, (hue * 180.) as i32);
        }
        if sharp > 0. {
            pic = image::imageops::unsharpen(&pic, sharp * 2., 3);
        }
        for p in pic.pixels_mut() {
            if [brightness, contrast, saturation, white] != [0.; 4] {
                let [r, g, b, _] = p.0.map(f32::from);
                let luma = r * 0.299 + g * 0.587 + b * 0.114;
                for (v, tint) in p.0[..3].iter_mut().zip([white, 0., -white]) {
                    let color = f32::from(*v);
                    let mixed = color + (color - luma) * saturation;
                    *v = ((mixed - 128.) * (1. + contrast) + 128. + brightness * 128. + tint * 64.)
                        .clamp(0., 255.) as u8;
                }
            }
            p.0.swap(0, 2);
        }
        let (width, height) = pic.dimensions();
        let [x, y, w, h] = settings.normalized(width, height);
        // WebRTC rounds VP9 frames down to multiples of four. Keep the preview identical.
        let axis = |origin: f32, fraction: f32, full: u32| {
            let span = ((fraction * full as f32).round() as u32).min(full);
            let aligned = (span & !3).max(4).min(full);
            let offset = (origin * full as f32).round() as u32 + span.saturating_sub(aligned) / 2;
            (offset.min(full - aligned), aligned)
        };
        let (left, cw) = axis(x, w, width);
        let (top, ch) = axis(y, h, height);
        let region = image::imageops::crop_imm(&pic, left, top, cw, ch).to_image();
        let frame = |p: RgbaImage| Frame {
            width: p.width(),
            height: p.height(),
            pixels: p.into_raw(),
        };
        View {
            raw: frame(pic),
            output: frame(region),
            seq: SEQ.fetch_add(1, Ordering::Relaxed),
        }
    }

    fn yuyv_to_rgba(yuyv: &[u8], width: u32, height: u32) -> Vec<u8> {
        let pixels = (width as usize) * (height as usize);
        let mut out = vec![0u8; pixels * 4];
        let pairs = (pixels / 2).min(yuyv.len() / 4);
        for i in 0..pairs {
            let y0 = i32::from(yuyv[i * 4]);
            let u = i32::from(yuyv[i * 4 + 1]) - 128;
            let y1 = i32::from(yuyv[i * 4 + 2]);
            let v = i32::from(yuyv[i * 4 + 3]) - 128;

            for (offset, y) in [(0usize, y0), (4usize, y1)] {
                let c = y - 16;
                let r = ((298 * c + 409 * v + 128) >> 8).clamp(0, 255) as u8;
                let g = ((298 * c - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u8;
                let b = ((298 * c + 516 * u + 128) >> 8).clamp(0, 255) as u8;
                let idx = i * 8 + offset;
                out[idx] = r;
                out[idx + 1] = g;
                out[idx + 2] = b;
                out[idx + 3] = 255;
            }
        }
        out
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn crop_proportions_and_pixels() {
            let mut s = Settings {
                aspect: 3,
                ..Default::default()
            };
            s.fit(160, 90);
            let mut image = RgbaImage::new(160, 90);
            image.put_pixel(36, 1, image::Rgba([1, 2, 3, 255]));
            let view = process(image, s);
            assert_eq!((view.output.width, view.output.height), (88, 88));
            assert_eq!(&view.output.pixels[..4], &[3, 2, 1, 255]);
            s.aspect = 1;
            s.fit(640, 480);
            let mut wide = RgbaImage::new(640, 480);
            wide.put_pixel(0, 60, image::Rgba([1, 2, 3, 255]));
            let cropped = process(wide, s).output;
            assert_eq!((cropped.width, cropped.height), (640, 360));
            assert_eq!(&cropped.pixels[..4], &[3, 2, 1, 255]);
        }
    }
}
