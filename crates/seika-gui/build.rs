fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let livekit_rtc = std::env::var_os("CARGO_FEATURE_LIVEKIT_RTC").is_some();
    if target_os == "linux" && livekit_rtc {
        // webrtc-sys 0.4.0 compiles libwebrtc's XDG Screencast portal against GLib/GIO headers
        // without emitting link flags; link GLib/GObject/GIO explicitly for Linux desktop builds.
        println!("cargo:rustc-link-arg=-Wl,--push-state,--no-as-needed");
        println!("cargo:rustc-link-arg=-lgio-2.0");
        println!("cargo:rustc-link-arg=-lgobject-2.0");
        println!("cargo:rustc-link-arg=-lglib-2.0");
        println!("cargo:rustc-link-arg=-Wl,--pop-state");
    }
}
