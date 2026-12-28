use seika_core::{APP_ID, APP_NAME};
mod app;
mod cache;
mod emoji;
mod kde_badge;
mod links;
mod material;
mod metrics;
mod notifications;
mod pip;
mod preview;
mod rich;
mod theme;
mod workspace;

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use image::RgbaImage;
use seika_media::probe_capabilities;
use tracing_subscriber::EnvFilter;

use crate::app::SeikaApp;

pub(crate) const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/io.github.yrmuq.Seika.png");

fn load_app_icon() -> Option<Arc<RgbaImage>> {
    image::load_from_memory_with_format(APP_ICON_PNG, image::ImageFormat::Png)
        .ok()
        .map(|img| Arc::new(img.to_rgba8()))
}

/// Ensures Wayland compositors (KDE Plasma, GNOME, wlroots) can resolve the window and taskbar
/// icon for `app_id = io.github.yrmuq.Seika` even when launched directly as a portable AppImage.
fn ensure_linux_desktop_icon() {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local/share"))
        });

    let Some(data_home) = data_home else {
        return;
    };

    let icon_dir = data_home.join("icons/hicolor/256x256/apps");
    let icon_path = icon_dir.join(format!("{APP_ID}.png"));
    let mut updated = false;
    if std::fs::create_dir_all(&icon_dir).is_ok() {
        let needs_write = std::fs::read(&icon_path).as_deref().ok() != Some(APP_ICON_PNG);
        if needs_write && std::fs::write(&icon_path, APP_ICON_PNG).is_ok() {
            updated = true;
        }
    }

    let exec_path = std::env::var("APPIMAGE")
        .ok()
        .filter(|p| !p.is_empty())
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.to_str().map(String::from))
        });

    let icon_value = icon_path.to_str().unwrap_or(APP_ID).to_string();

    if let Some(exec_path) = exec_path {
        let apps_dir = data_home.join("applications");
        let desktop_path = apps_dir.join(format!("{APP_ID}.desktop"));
        if std::fs::create_dir_all(&apps_dir).is_ok() {
            let escaped_exec = if exec_path.contains(' ') {
                format!("\"{exec_path}\"")
            } else {
                exec_path.clone()
            };
            let content = format!(
                "[Desktop Entry]\n\
                 Type=Application\n\
                 Name={APP_NAME}\n\
                 Comment=High-FPS voice, video, screen sharing and chat client\n\
                 Exec={escaped_exec} %u\n\
                 Icon={icon_value}\n\
                 Terminal=false\n\
                 Categories=Network;Chat;AudioVideo;\n\
                 StartupNotify=true\n\
                 StartupWMClass={APP_ID}\n"
            );
            let existing = std::fs::read_to_string(&desktop_path).unwrap_or_default();
            if existing != content && std::fs::write(&desktop_path, content).is_ok() {
                updated = true;
            }
        }
    }

    if updated {
        let apps_dir = data_home.join("applications");
        let _ = std::process::Command::new("update-desktop-database")
            .arg(&apps_dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let _ = std::process::Command::new("kbuildsycoca6")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,libwebrtc=off,gpui::text_system=error")),
        )
        .init();

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("{APP_NAME} {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "{APP_NAME} {} — Native GPUI Linux client\n\nUsage:\n  seika-desktop [--window] [--check-media] [--version] [--help]",
            env!("CARGO_PKG_VERSION")
        );
        return;
    }
    if args.iter().any(|a| a == "--check-media") {
        let caps = probe_capabilities();
        println!(
            "{}",
            serde_json::to_string_pretty(&caps).unwrap_or_else(|_| "{}".to_string())
        );
        return;
    }

    ensure_linux_desktop_icon();
    let window_icon = load_app_icon();

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let _tokio_guard = rt.enter();

    gpui_platform::application().run(move |cx: &mut App| {
        // Linux font matching otherwise uses the variable font's ExtraLight default.
        const FONTS: [&[u8]; 9] = [
            include_bytes!("../../../assets/fonts/SeikaEmoji.ttf"),
            include_bytes!("../../../assets/fonts/Inter-Regular.ttf"),
            include_bytes!("../../../assets/fonts/Inter-Medium.ttf"),
            include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf"),
            include_bytes!("../../../assets/fonts/Inter-Bold.ttf"),
            include_bytes!("../../../assets/fonts/Manrope-Regular.ttf"),
            include_bytes!("../../../assets/fonts/Manrope-Medium.ttf"),
            include_bytes!("../../../assets/fonts/Manrope-SemiBold.ttf"),
            include_bytes!("../../../assets/fonts/Manrope-Bold.ttf"),
        ];
        let fonts = FONTS.map(std::borrow::Cow::Borrowed);
        if let Err(error) = cx.text_system().add_fonts(fonts.into()) {
            tracing::warn!(%error, "Could not load bundled fonts");
        }
        let bounds = Bounds::centered(None, size(px(1220.0), px(780.0)), cx);
        let rt_clone = rt.clone();
        let icon_clone = window_icon.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_decorations: Some(gpui::WindowDecorations::Client),
                window_background: gpui::WindowBackgroundAppearance::Transparent,
                titlebar: Some(TitlebarOptions {
                    title: Some(APP_NAME.into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                icon: icon_clone,
                app_id: Some(APP_ID.to_string()),
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| SeikaApp::new(rt_clone, window, cx));
                cx.activate(true);
                view
            },
        )
        .detach();
    });
}
