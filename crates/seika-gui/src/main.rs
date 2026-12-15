mod app;
mod theme;

use std::sync::Arc;

use gpui::{App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use seika_media::probe_capabilities;
use tracing_subscriber::EnvFilter;

use crate::app::SeikaApp;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("Seika {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "Seika {} — Native GPUI Linux client\n\nUsage:\n  seika-desktop [--window] [--check-media] [--version] [--help]",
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

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );

    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1220.0), px(780.0)), cx);
        let rt_clone = rt.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Seika".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                app_id: Some("io.github.yrmuq.Seika".to_string()),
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
