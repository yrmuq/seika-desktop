fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let livekit_rtc = std::env::var_os("CARGO_FEATURE_LIVEKIT_RTC").is_some();
    if target_os == "linux" && livekit_rtc {
        println!("cargo:rustc-link-arg-tests=-Wl,--push-state,--no-as-needed");
        println!("cargo:rustc-link-arg-tests=-lgio-2.0");
        println!("cargo:rustc-link-arg-tests=-lgobject-2.0");
        println!("cargo:rustc-link-arg-tests=-lglib-2.0");
        println!("cargo:rustc-link-arg-tests=-Wl,--pop-state");
    }
}
