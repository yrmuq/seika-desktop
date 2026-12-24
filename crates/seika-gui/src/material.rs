use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use image::DynamicImage;
use image::imageops::FilterType;
use tokio::sync::oneshot;

pub const DEFAULT_SEED: u32 = 0x5288c1;
const PROBE_INTERVAL: Duration = Duration::from_secs(4);
const SUPPORTED_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "jxl", "webp", "avif", "heic", "heif", "bmp", "tiff", "tif", "tga",
    "gif", "ico", "qoi", "svg", "svgz", "exr", "hdr", "pnm", "ppm", "pgm", "pbm", "jp2", "j2k",
];

#[derive(Debug, Clone, Copy)]
pub struct MaterialColors {
    pub bg: u32,
    pub chat_bg: u32,
    pub sidebar: u32,
    pub surface: u32,
    pub surface_alt: u32,
    pub item_hover: u32,
    pub border: u32,
    pub divider: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub bubble_out: u32,
    pub bubble_in: u32,
    pub attachment_bg: u32,
    pub badge_bg: u32,
    pub bot_badge: u32,
}

#[derive(Debug, Clone)]
pub struct WallpaperProbe {
    pub auto_detected: bool,
    pub path: Option<PathBuf>,
    pub mtime: Option<SystemTime>,
    pub seed: Option<u32>,
}

#[derive(Default)]
pub struct MaterialState {
    pub auto_detected: bool,
    pub probed: bool,
    pub active_seed: Option<u32>,
    last_path: Option<PathBuf>,
    last_mtime: Option<SystemTime>,
    last_dark: Option<bool>,
    last_probe: Option<Instant>,
    probe_rx: Option<oneshot::Receiver<WallpaperProbe>>,
    upload_rx: Option<oneshot::Receiver<Option<u32>>>,
}

impl MaterialState {
    pub fn with_saved_seed(seed: Option<u32>) -> Self {
        Self {
            active_seed: seed,
            ..Default::default()
        }
    }

    pub fn invalidate_probe(&mut self) {
        self.last_probe = None;
        self.last_dark = None;
    }

    pub fn start_upload(&mut self, rt: &tokio::runtime::Runtime) {
        if self.upload_rx.is_some() {
            return;
        }
        let (tx, rx) = oneshot::channel();
        self.upload_rx = Some(rx);
        rt.spawn_blocking(move || {
            let seed = rfd::FileDialog::new()
                .add_filter("Images", SUPPORTED_EXTENSIONS)
                .pick_file()
                .and_then(|path| extract_seed_from_path(&path));
            let _ = tx.send(seed);
        });
    }

    pub fn poll(
        &mut self,
        enabled: bool,
        dark: bool,
        rt: &tokio::runtime::Runtime,
    ) -> (bool, Option<u32>) {
        let mut changed = false;
        let mut uploaded_seed = None;

        if let Some(rx) = &mut self.upload_rx {
            match rx.try_recv() {
                Ok(seed) => {
                    self.upload_rx = None;
                    if let Some(s) = seed {
                        self.active_seed = Some(s);
                        uploaded_seed = Some(s);
                        changed = true;
                    }
                }
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.upload_rx = None;
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }

        if let Some(rx) = &mut self.probe_rx {
            match rx.try_recv() {
                Ok(res) => {
                    self.probe_rx = None;
                    let prev_auto = self.auto_detected;
                    let prev_probed = self.probed;
                    self.probed = true;
                    self.auto_detected = res.auto_detected;
                    if res.auto_detected {
                        self.last_path = res.path;
                        self.last_mtime = res.mtime;
                        if let Some(seed) = res.seed
                            && self.active_seed != Some(seed)
                        {
                            self.active_seed = Some(seed);
                            changed = true;
                        }
                    } else {
                        self.last_path = None;
                        self.last_mtime = None;
                    }
                    if prev_auto != self.auto_detected || !prev_probed {
                        changed = true;
                    }
                }
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.probe_rx = None;
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }

        if enabled && self.probe_rx.is_none() {
            let need_probe = !self.probed
                || self.last_dark != Some(dark)
                || self
                    .last_probe
                    .is_none_or(|t| t.elapsed() >= PROBE_INTERVAL);
            if need_probe {
                self.last_dark = Some(dark);
                self.last_probe = Some(Instant::now());
                let cached_path = self.last_path.clone();
                let cached_mtime = self.last_mtime;
                let (tx, rx) = oneshot::channel();
                self.probe_rx = Some(rx);
                rt.spawn_blocking(move || {
                    let res = probe_desktop_wallpaper(dark, cached_path.as_deref(), cached_mtime);
                    let _ = tx.send(res);
                });
            }
        }

        (changed, uploaded_seed)
    }
}

pub fn palette_from_seed(seed: u32, dark: bool) -> MaterialColors {
    let (_, raw_c, raw_h) = rgb_to_oklch(seed);
    let h = if raw_c < 0.015 { 248.0 } else { raw_h };
    let h_tertiary = (h + 60.0).rem_euclid(360.0);
    let c_p = if raw_c < 0.015 {
        0.10
    } else {
        raw_c.clamp(0.08, 0.17)
    };
    let c_n = (c_p * 0.11).clamp(0.008, 0.022);
    let c_nv = (c_p * 0.19).clamp(0.014, 0.036);

    if dark {
        MaterialColors {
            bg: oklch_to_rgb(0.15, c_n, h),
            chat_bg: oklch_to_rgb(0.17, c_n, h),
            sidebar: oklch_to_rgb(0.18, c_n, h),
            surface: oklch_to_rgb(0.20, c_n * 1.1, h),
            surface_alt: oklch_to_rgb(0.25, c_nv, h),
            item_hover: oklch_to_rgb(0.23, c_nv, h),
            border: oklch_to_rgb(0.28, c_nv, h),
            divider: oklch_to_rgb(0.34, c_nv, h),
            text: oklch_to_rgb(0.93, c_n * 0.5, h),
            muted: oklch_to_rgb(0.73, c_nv * 0.85, h),
            accent: oklch_to_rgb(0.76, c_p.clamp(0.10, 0.16), h),
            bubble_out: oklch_to_rgb(0.34, (c_p * 0.68).clamp(0.06, 0.12), h),
            bubble_in: oklch_to_rgb(0.24, c_nv, h),
            attachment_bg: oklch_to_rgb(0.205, c_nv * 1.15, h),
            badge_bg: oklch_to_rgb(0.31, c_nv * 1.25, h),
            bot_badge: oklch_to_rgb(0.62, c_p.clamp(0.10, 0.15), h_tertiary),
        }
    } else {
        MaterialColors {
            bg: oklch_to_rgb(0.945, c_n * 0.9, h),
            chat_bg: oklch_to_rgb(0.925, c_n * 1.1, h),
            sidebar: oklch_to_rgb(0.98, c_n * 0.6, h),
            surface: oklch_to_rgb(0.985, c_n * 0.5, h),
            surface_alt: oklch_to_rgb(0.93, c_nv * 0.85, h),
            item_hover: oklch_to_rgb(0.92, c_nv * 0.95, h),
            border: oklch_to_rgb(0.86, c_nv * 0.9, h),
            divider: oklch_to_rgb(0.79, c_nv, h),
            text: oklch_to_rgb(0.20, c_n, h),
            muted: oklch_to_rgb(0.47, c_nv, h),
            accent: oklch_to_rgb(0.52, c_p.clamp(0.11, 0.17), h),
            bubble_out: oklch_to_rgb(0.89, (c_p * 0.55).clamp(0.05, 0.10), h),
            bubble_in: oklch_to_rgb(0.97, c_n * 0.7, h),
            attachment_bg: oklch_to_rgb(0.91, c_nv * 0.95, h),
            badge_bg: oklch_to_rgb(0.88, c_p * 0.45, h),
            bot_badge: oklch_to_rgb(0.50, c_p.clamp(0.10, 0.15), h_tertiary),
        }
    }
}

pub fn extract_seed_from_path(path: &Path) -> Option<u32> {
    let img = load_image_for_seed(path)?;
    Some(extract_seed_from_image(&img))
}

fn load_image_for_seed(path: &Path) -> Option<DynamicImage> {
    if let Ok(img) = image::open(path) {
        return Some(img);
    }
    decode_with_host_tool(path)
}

fn clean_ld_library_path(raw: &str, appdir: &str) -> String {
    let prefix = appdir.trim_end_matches('/');
    raw.split(':')
        .filter(|entry| {
            !entry.is_empty() && !entry.starts_with(prefix) && !entry.contains("/.mount_")
        })
        .collect::<Vec<_>>()
        .join(":")
}

pub(crate) fn host_command(cmd: &str) -> Command {
    let mut command = Command::new(cmd);
    if let Some(appdir) = std::env::var_os("APPDIR").and_then(|v| v.into_string().ok()) {
        if let Some(orig) = std::env::var_os("APPIMAGE_ORIGINAL_LD_LIBRARY_PATH") {
            command.env("LD_LIBRARY_PATH", orig);
        } else if let Some(ld) =
            std::env::var_os("LD_LIBRARY_PATH").and_then(|v| v.into_string().ok())
        {
            let cleaned = clean_ld_library_path(&ld, &appdir);
            if cleaned.is_empty() {
                command.env_remove("LD_LIBRARY_PATH");
            } else {
                command.env("LD_LIBRARY_PATH", cleaned);
            }
        }
        for key in ["GIO_MODULE_DIR", "QT_PLUGIN_PATH", "QML2_IMPORT_PATH"] {
            if std::env::var_os(key)
                .and_then(|v| v.into_string().ok())
                .is_some_and(|v| v.starts_with(&appdir))
            {
                command.env_remove(key);
            }
        }
    }
    command
}

fn run_to_temp_png(cmd: &str, args: &[&std::ffi::OsStr], out_path: &Path) -> Option<DynamicImage> {
    let _ = std::fs::remove_file(out_path);
    let status = host_command(cmd).args(args).status().ok()?;
    if !status.success() {
        let _ = std::fs::remove_file(out_path);
        return None;
    }
    let img = image::open(out_path).ok();
    let _ = std::fs::remove_file(out_path);
    img
}

fn run_to_stdout_image(cmd: &str, args: &[&std::ffi::OsStr]) -> Option<DynamicImage> {
    let out = host_command(cmd).args(args).output().ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    image::load_from_memory(&out.stdout).ok()
}

fn decode_with_host_tool(path: &Path) -> Option<DynamicImage> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let tmp = tempfile::Builder::new()
        .prefix("seika-wall-")
        .suffix(".png")
        .tempfile()
        .ok()?;
    let tmp_path = tmp.into_temp_path();
    let out_path = tmp_path.to_path_buf();
    let in_os = path.as_os_str();
    let out_os = out_path.as_os_str();

    if ext == "jxl"
        && let Some(img) = run_to_temp_png("djxl", &[in_os, out_os], &out_path)
    {
        return Some(img);
    }
    if matches!(ext.as_str(), "svg" | "svgz")
        && let Some(img) = run_to_stdout_image(
            "rsvg-convert",
            &[
                "-f".as_ref(),
                "png".as_ref(),
                "-w".as_ref(),
                "256".as_ref(),
                in_os,
            ],
        )
    {
        return Some(img);
    }
    if ext == "avif"
        && let Some(img) = run_to_temp_png("avifdec", &[in_os, out_os], &out_path)
    {
        return Some(img);
    }
    if matches!(ext.as_str(), "avif" | "heic" | "heif")
        && let Some(img) = run_to_temp_png("heif-convert", &[in_os, out_os], &out_path)
    {
        return Some(img);
    }

    let mut frame_arg = std::ffi::OsString::from(in_os);
    frame_arg.push("[0]");
    for tool in ["magick", "convert"] {
        if let Some(img) = run_to_stdout_image(
            tool,
            &[
                frame_arg.as_os_str(),
                "-thumbnail".as_ref(),
                "256x256".as_ref(),
                "png:-".as_ref(),
            ],
        ) {
            return Some(img);
        }
    }
    if let Some(img) = run_to_stdout_image(
        "ffmpeg",
        &[
            "-loglevel".as_ref(),
            "error".as_ref(),
            "-i".as_ref(),
            in_os,
            "-frames:v".as_ref(),
            "1".as_ref(),
            "-vf".as_ref(),
            "scale=256:-1".as_ref(),
            "-f".as_ref(),
            "image2pipe".as_ref(),
            "-vcodec".as_ref(),
            "png".as_ref(),
            "-".as_ref(),
        ],
    ) {
        return Some(img);
    }
    run_to_temp_png(
        "gdk-pixbuf-thumbnailer",
        &["-s".as_ref(), "256".as_ref(), in_os, out_os],
        &out_path,
    )
}

pub fn extract_seed_from_image(img: &DynamicImage) -> u32 {
    let small = img.resize(128, 128, FilterType::Triangle).to_rgb8();
    let mut bucket_weight = [0.0f64; 36];
    let mut bucket_c = [0.0f64; 36];
    let mut bucket_l = [0.0f64; 36];
    let mut fallback_sum = [0.0f64; 3];
    let mut fallback_w = 0.0f64;

    for px in small.pixels() {
        let hex = ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | (px[2] as u32);
        let (l, c, h) = rgb_to_oklch(hex);
        if !(0.15..=0.88).contains(&l) {
            continue;
        }
        let w = (c as f64) * (1.0 - (l as f64 - 0.55).abs()).max(0.25);
        fallback_sum[0] += px[0] as f64 * (w + 0.01);
        fallback_sum[1] += px[1] as f64 * (w + 0.01);
        fallback_sum[2] += px[2] as f64 * (w + 0.01);
        fallback_w += w + 0.01;
        if c < 0.035 {
            continue;
        }
        let b = ((h / 10.0).floor() as usize) % 36;
        let score = (c as f64).powf(1.4) * (1.0 - (l as f64 - 0.55).abs() * 0.9).max(0.2);
        bucket_weight[b] += score;
        bucket_c[b] += c as f64 * score;
        bucket_l[b] += l as f64 * score;
    }

    let mut best_b = None;
    let mut best_score = 0.0f64;
    for b in 0..36 {
        let prev = (b + 35) % 36;
        let next = (b + 1) % 36;
        let cluster = bucket_weight[b] + 0.5 * bucket_weight[prev] + 0.5 * bucket_weight[next];
        if cluster > best_score {
            best_score = cluster;
            best_b = Some(b);
        }
    }

    if let Some(b) = best_b
        && best_score > 0.01
    {
        let w = bucket_weight[b].max(1e-6);
        let avg_c = (bucket_c[b] / w) as f32;
        let avg_l = ((bucket_l[b] / w) as f32).clamp(0.45, 0.65);
        let hue = b as f32 * 10.0 + 5.0;
        return oklch_to_rgb(avg_l, avg_c.clamp(0.08, 0.18), hue);
    }

    if fallback_w > 0.0 {
        let r = (fallback_sum[0] / fallback_w).round().clamp(0.0, 255.0) as u32;
        let g = (fallback_sum[1] / fallback_w).round().clamp(0.0, 255.0) as u32;
        let b = (fallback_sum[2] / fallback_w).round().clamp(0.0, 255.0) as u32;
        let hex = (r << 16) | (g << 8) | b;
        let (_, c, _) = rgb_to_oklch(hex);
        if c >= 0.02 {
            return hex;
        }
    }
    DEFAULT_SEED
}

pub fn probe_desktop_wallpaper(
    dark: bool,
    cached_path: Option<&Path>,
    cached_mtime: Option<SystemTime>,
) -> WallpaperProbe {
    let candidates = detect_wallpaper_candidates(dark);
    for path in candidates {
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if cached_path == Some(path.as_path()) && cached_mtime == mtime && mtime.is_some() {
            return WallpaperProbe {
                auto_detected: true,
                path: Some(path),
                mtime,
                seed: None,
            };
        }
        if let Some(seed) = extract_seed_from_path(&path) {
            return WallpaperProbe {
                auto_detected: true,
                path: Some(path),
                mtime,
                seed: Some(seed),
            };
        }
    }
    WallpaperProbe {
        auto_detected: false,
        path: None,
        mtime: None,
        seed: None,
    }
}

fn is_kde_session() -> bool {
    std::env::var_os("KDE_FULL_SESSION").is_some()
        || std::env::var("XDG_CURRENT_DESKTOP")
            .ok()
            .is_some_and(|v| v.to_ascii_lowercase().contains("kde"))
}

pub fn detect_wallpaper_candidates(dark: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if is_kde_session() {
        out.extend(detect_kde_plasma_candidates(dark));
        out.extend(detect_gsettings(dark));
    } else {
        out.extend(detect_gsettings(dark));
        out.extend(detect_kde_plasma_candidates(dark));
    }
    out.extend(detect_xfce());
    out.extend(detect_wlroots_or_x11());
    let mut unique = Vec::new();
    for p in out {
        if !unique.contains(&p) {
            unique.push(p);
        }
    }
    unique
}

fn is_native_image(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "ico"
    )
}

fn is_supported_image(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    SUPPORTED_EXTENSIONS.contains(&ext.as_str())
}

fn readable_images(path: PathBuf, dark: bool) -> Vec<PathBuf> {
    if path.is_dir() {
        return pick_plasma_package_images(&path, dark);
    }
    if path.is_file() && std::fs::File::open(&path).is_ok() {
        vec![path]
    } else {
        Vec::new()
    }
}

fn collect_sorted_images(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items: Vec<(bool, u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || !is_supported_image(&path) {
            continue;
        }
        if std::fs::File::open(&path).is_err() {
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        items.push((is_native_image(&path), size, path));
    }
    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    items.into_iter().map(|(_, _, p)| p).collect()
}

fn pick_plasma_package_images(dir: &Path, dark: bool) -> Vec<PathBuf> {
    let subdirs: &[&str] = if dark {
        &["contents/images_dark", "contents/images"]
    } else {
        &["contents/images", "contents/images_dark"]
    };
    let mut out = Vec::new();
    for sub in subdirs {
        out.extend(collect_sorted_images(&dir.join(sub)));
    }
    if out.is_empty() {
        out.extend(collect_sorted_images(dir));
    }
    out
}

fn parse_file_uri(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim().trim_matches(|c| c == '\'' || c == '"');
    if trimmed.is_empty() || trimmed == "none" {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("file://localhost/") {
        Some(PathBuf::from(format!("/{}", percent_decode(rest))))
    } else if let Some(rest) = trimmed.strip_prefix("file://") {
        let decoded = percent_decode(rest);
        Some(PathBuf::from(decoded))
    } else if trimmed.starts_with('/') {
        Some(PathBuf::from(trimmed))
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest))
    } else {
        None
    }
}

fn resolve_plasma_entry(raw: &str, dark: bool) -> Vec<PathBuf> {
    if let Some(path) = parse_file_uri(raw) {
        return readable_images(path, dark);
    }
    let name = raw.trim().trim_matches(|c| c == '\'' || c == '"');
    if name.is_empty() || name.contains('/') {
        return Vec::new();
    }
    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join(".local/share/wallpapers"));
    }
    if let Some(dirs) = std::env::var_os("XDG_DATA_DIRS").and_then(|v| v.into_string().ok()) {
        for dir in dirs.split(':').filter(|s| !s.is_empty()) {
            roots.push(PathBuf::from(dir).join("wallpapers"));
        }
    }
    roots.push(PathBuf::from("/usr/share/wallpapers"));
    let mut out = Vec::new();
    for root in roots {
        let pkg = root.join(name);
        if pkg.exists() {
            out.extend(readable_images(pkg, dark));
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn run_stdout(cmd: &str, args: &[&str]) -> Option<String> {
    let out = host_command(cmd).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

fn detect_gsettings(dark: bool) -> Vec<PathBuf> {
    let queries: &[(&str, &str)] = if dark {
        &[
            ("org.gnome.desktop.background", "picture-uri-dark"),
            ("org.gnome.desktop.background", "picture-uri"),
            ("org.cinnamon.desktop.background", "picture-uri"),
            ("org.mate.background", "picture-filename"),
        ]
    } else {
        &[
            ("org.gnome.desktop.background", "picture-uri"),
            ("org.cinnamon.desktop.background", "picture-uri"),
            ("org.mate.background", "picture-filename"),
        ]
    };
    let mut out = Vec::new();
    for &(schema, key) in queries {
        if let Some(raw) = run_stdout("gsettings", &["get", schema, key])
            && let Some(p) = parse_file_uri(&raw)
        {
            out.extend(readable_images(p, dark));
        }
    }
    out
}

fn config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

fn parse_plasma_entries(text: &str) -> Vec<String> {
    let mut image_entries = Vec::new();
    let mut slide_entries = Vec::new();
    let mut section = 0u8;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = if trimmed.contains("[Wallpaper][org.kde.image][General]") {
                1
            } else if trimmed.contains("[Wallpaper][org.kde.slideshow][General]") {
                2
            } else {
                0
            };
            continue;
        }
        if section == 1
            && let Some(val) = trimmed.strip_prefix("Image=")
        {
            let v = val.trim();
            if !v.is_empty() {
                image_entries.push(v.to_string());
            }
        } else if section == 2 {
            if let Some(val) = trimmed.strip_prefix("Image=") {
                let v = val.trim();
                if !v.is_empty() {
                    slide_entries.push(v.to_string());
                }
            } else if let Some(val) = trimmed.strip_prefix("SlidePaths=") {
                for item in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    slide_entries.push(item.to_string());
                }
            }
        }
    }
    image_entries.extend(slide_entries);
    image_entries
}

fn detect_kde_plasma_candidates(dark: bool) -> Vec<PathBuf> {
    let Some(path) = config_home().map(|c| c.join("plasma-org.kde.plasma.desktop-appletsrc"))
    else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in parse_plasma_entries(&text) {
        out.extend(resolve_plasma_entry(&entry, dark));
    }
    out
}

fn detect_xfce() -> Vec<PathBuf> {
    let Some(out_text) = run_stdout("xfconf-query", &["-c", "xfce4-desktop", "-l", "-v"]) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in out_text.lines() {
        let mut parts = line.splitn(2, char::is_whitespace);
        let key = parts.next().unwrap_or_default();
        let val = parts.next().unwrap_or_default().trim();
        if key.ends_with("/last-image")
            && let Some(p) = parse_file_uri(val)
        {
            out.extend(readable_images(p, false));
        }
    }
    out
}

fn detect_wlroots_or_x11() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(out_text) = run_stdout("swww", &["query"]) {
        for line in out_text.lines() {
            if let Some((_, rhs)) = line.split_once("image:")
                && let Some(p) = parse_file_uri(rhs)
            {
                out.extend(readable_images(p, false));
            }
        }
    }
    if let Some(cfg) = config_home() {
        if let Ok(text) = std::fs::read_to_string(cfg.join("hypr/hyprpaper.conf")) {
            for line in text.lines() {
                let t = line.trim();
                if let Some(rest) = t.strip_prefix("wallpaper")
                    && let Some((_, val)) = rest.split_once('=')
                {
                    let candidate = val.split(',').next_back().unwrap_or(val).trim();
                    if let Some(p) = parse_file_uri(candidate) {
                        out.extend(readable_images(p, false));
                    }
                }
            }
        }
        if let Ok(text) = std::fs::read_to_string(cfg.join("nitrogen/bg-saved.cfg")) {
            for line in text.lines() {
                if let Some(val) = line.trim().strip_prefix("file=")
                    && let Some(p) = parse_file_uri(val)
                {
                    out.extend(readable_images(p, false));
                }
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME")
        && let Ok(text) = std::fs::read_to_string(PathBuf::from(home).join(".fehbg"))
    {
        for token in text.split('\'') {
            if token.starts_with('/') {
                out.extend(readable_images(PathBuf::from(token), false));
            }
        }
    }
    out
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

pub fn rgb_to_oklch(hex: u32) -> (f32, f32, f32) {
    let r = srgb_to_linear(((hex >> 16) & 0xff) as f32 / 255.0);
    let g = srgb_to_linear(((hex >> 8) & 0xff) as f32 / 255.0);
    let b = srgb_to_linear((hex & 0xff) as f32 / 255.0);

    let l = (0.41222147 * r + 0.53633254 * g + 0.05144599 * b).cbrt();
    let m = (0.2119035 * r + 0.6806995 * g + 0.10739696 * b).cbrt();
    let s = (0.08830246 * r + 0.28171884 * g + 0.6299787 * b).cbrt();

    let ok_l = 0.21045426 * l + 0.7936178 * m - 0.00407205 * s;
    let ok_a = 1.9779985 * l - 2.4285922 * m + 0.4505937 * s;
    let ok_b = 0.02590404 * l + 0.78277177 * m - 0.80867577 * s;

    let c = (ok_a * ok_a + ok_b * ok_b).sqrt();
    let h = ok_b.atan2(ok_a).to_degrees().rem_euclid(360.0);
    (ok_l.clamp(0.0, 1.0), c.max(0.0), h)
}

fn oklch_to_linear_rgb(ok_l: f32, c: f32, h_rad: f32) -> (f32, f32, f32) {
    let ok_a = c * h_rad.cos();
    let ok_b = c * h_rad.sin();

    let l_ = ok_l + 0.39633778 * ok_a + 0.21580376 * ok_b;
    let m_ = ok_l - 0.10556135 * ok_a - 0.06385417 * ok_b;
    let s_ = ok_l - 0.08948418 * ok_a - 1.2914855 * ok_b;

    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;

    let r = 4.0767417 * l - 3.3077116 * m + 0.23096994 * s;
    let g = -1.268438 * l + 2.6097574 * m - 0.34131938 * s;
    let b = -0.00419609 * l - 0.7034186 * m + 1.7076147 * s;
    (r, g, b)
}

pub fn oklch_to_rgb(ok_l: f32, c: f32, h_deg: f32) -> u32 {
    let ok_l = ok_l.clamp(0.0, 1.0);
    let h_rad = h_deg.rem_euclid(360.0).to_radians();
    let in_gamut = |ch: f32| {
        let (r, g, b) = oklch_to_linear_rgb(ok_l, ch, h_rad);
        (0.0..=1.0).contains(&r) && (0.0..=1.0).contains(&g) && (0.0..=1.0).contains(&b)
    };
    let chroma = if in_gamut(c) {
        c
    } else {
        let mut lo = 0.0f32;
        let mut hi = c.max(0.0);
        for _ in 0..12 {
            let mid = (lo + hi) * 0.5;
            if in_gamut(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    };
    let (r, g, b) = oklch_to_linear_rgb(ok_l, chroma, h_rad);
    let ru = (linear_to_srgb(r) * 255.0).round().clamp(0.0, 255.0) as u32;
    let gu = (linear_to_srgb(g) * 255.0).round().clamp(0.0, 255.0) as u32;
    let bu = (linear_to_srgb(b) * 255.0).round().clamp(0.0, 255.0) as u32;
    (ru << 16) | (gu << 8) | bu
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklch_roundtrip_preserves_color() {
        for hex in [0x3390ec, 0xe53935, 0x4fae4e, 0x8b5cf6, 0xf59e0b] {
            let (l, c, h) = rgb_to_oklch(hex);
            let out = oklch_to_rgb(l, c, h);
            for shift in [16, 8, 0] {
                let a = ((hex >> shift) & 0xff) as i32;
                let b = ((out >> shift) & 0xff) as i32;
                assert!((a - b).abs() <= 2, "hex={hex:#06x} out={out:#06x}");
            }
        }
    }

    #[test]
    fn extract_seed_picks_dominant_hue() {
        let img = image::RgbImage::from_pixel(32, 32, image::Rgb([30, 175, 95]));
        let seed = extract_seed_from_image(&DynamicImage::ImageRgb8(img));
        let (_, c, h) = rgb_to_oklch(seed);
        assert!(c > 0.05);
        assert!((120.0..=180.0).contains(&h), "unexpected hue {h}");
    }

    #[test]
    fn parse_uri_and_plasma_config() {
        assert_eq!(
            parse_file_uri("'file:///home/user/My%20Wallpaper.png'"),
            Some(PathBuf::from("/home/user/My Wallpaper.png"))
        );
        assert_eq!(
            parse_file_uri("file://localhost/usr/share/wall.jxl"),
            Some(PathBuf::from("/usr/share/wall.jxl"))
        );
        let cfg = "[Containments][1][Wallpaper][org.kde.image][General]\nImage=\n[Containments][2][Wallpaper][org.kde.image][General]\nImage=file:///usr/share/wall.jxl\n[Containments][3][Wallpaper][org.kde.slideshow][General]\nSlidePaths=/usr/share/wallpapers/Next\n";
        assert_eq!(
            parse_plasma_entries(cfg),
            vec!["file:///usr/share/wall.jxl", "/usr/share/wallpapers/Next"]
        );
        assert_eq!(
            clean_ld_library_path("/tmp/.mount_Seika/usr/lib:/usr/lib64", "/tmp/.mount_Seika"),
            "/usr/lib64"
        );
    }

    #[test]
    fn material_palette_separates_dark_and_light() {
        let dark = palette_from_seed(0x2e7d32, true);
        let light = palette_from_seed(0x2e7d32, false);
        assert_ne!(dark.bg, light.bg);
        assert_ne!(dark.bubble_out, dark.attachment_bg);
        assert_ne!(light.bubble_in, light.attachment_bg);
    }
}
