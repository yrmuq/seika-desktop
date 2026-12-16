fn main() {
    println!("cargo::rustc-check-cfg=cfg(seika_has_pipewire)");
    println!("cargo:rerun-if-changed=src/pw_capture.c");

    if std::env::var_os("CARGO_FEATURE_LIVEKIT_RTC").is_none() {
        return;
    }

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }

    // Probe PipeWire headers ONLY (`cargo_metadata(false)` so we never link `-lpipewire-0.3`).
    // `pw_capture.c` resolves `libpipewire-0.3.so.0` dynamically via `dlopen` at runtime,
    // keeping portable AppImage binaries free of a hard PipeWire shared-library dependency.
    match pkg_config::Config::new()
        .cargo_metadata(false)
        .probe("libpipewire-0.3")
    {
        Ok(lib) => {
            let mut build = cc::Build::new();
            build.file("src/pw_capture.c");
            for path in lib.include_paths {
                build.include(path);
            }
            build.flag_if_supported("-Wno-unused-parameter");
            build.flag_if_supported("-Wno-missing-field-initializers");
            build.compile("seika_pw_capture");
            println!("cargo:rustc-cfg=seika_has_pipewire");
            println!("cargo:rustc-link-lib=dylib=dl");
            println!("cargo:rustc-link-lib=dylib=pthread");
        }
        Err(err) => {
            println!(
                "cargo:warning=libpipewire-0.3-dev not found ({err}); Wayland PipeWire screen/audio capture disabled in this build"
            );
        }
    }
}
