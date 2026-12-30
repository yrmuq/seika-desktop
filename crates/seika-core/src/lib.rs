pub mod client;
pub mod config;
pub mod errors;
pub mod i18n;
pub mod models;

pub const DEVELOPMENT: bool = cfg!(debug_assertions) || option_env!("SEIKA_DEV").is_some();
pub const APP_ID: &str = if DEVELOPMENT {
    "io.github.yrmuq.Seika.Dev"
} else {
    "io.github.yrmuq.Seika"
};
pub const APP_NAME: &str = if DEVELOPMENT { "Seika dev" } else { "Seika" };

#[cfg(test)]
mod tests {
    use super::config::{AppConfig, LanguagePref, ThemePref};
    use super::i18n::{Catalog, detect_system_language};

    #[test]
    fn debug_build_uses_its_own_data_and_name() {
        if cfg!(debug_assertions) {
            assert_eq!(super::APP_NAME, "Seika dev");
            assert!(AppConfig::config_path().ends_with("io.github.yrmuq.Seika.Dev/config.json"));
        }
    }

    #[test]
    fn config_roundtrip_and_domain_switch() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.theme, ThemePref::System);
        assert_eq!(cfg.language, LanguagePref::Auto);
        cfg.set_server_url("https://new-domain.example.com/");
        assert_eq!(cfg.server_url, "https://new-domain.example.com");
        let raw = serde_json::to_string(&cfg).unwrap();
        let parsed: AppConfig = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed.server_url, "https://new-domain.example.com");
    }

    #[test]
    fn rose_preserves_saved_appearance_settings() {
        for (theme, name) in [
            (ThemePref::RoseWhite, "rose-white"),
            (ThemePref::RoseBlack, "rose-black"),
        ] {
            let config = AppConfig {
                theme,
                accent_color: Some("#dbbeed".into()),
                material_you: true,
                material_seed: Some("#112233".into()),
                ..Default::default()
            };
            let json = serde_json::to_value(&config).unwrap();
            assert_eq!(json["theme"], name);
            let mut restored: AppConfig = serde_json::from_value(json).unwrap();
            assert_eq!(restored.theme, theme);
            assert!(!restored.uses_material_you());
            restored.theme = ThemePref::System;
            assert!(restored.uses_material_you());
            assert_eq!(restored.material_seed, config.material_seed);
            assert_eq!(restored.accent_color, config.accent_color);
        }
    }

    #[test]
    fn i18n_catalog_fallback_and_placeholders() {
        let en = Catalog::parse(
            "\u{feff}; code = en\n; name = English\n1 = Seika = Seika\n58 = Error ({code}): {message} = Error ({code}): {message}\n",
        );
        let ru = Catalog::parse(
            "; code = ru\n; name = Русский\n1 = Seika = Seika\n58 = Error ({code}): {message} = Ошибка ({bad}): {message}\n",
        );
        assert_eq!(ru.resolve(&en, 1), "Seika");
        assert_eq!(ru.resolve(&en, 58), "Error ({code}): {message}");
        assert_eq!(detect_system_language(Some("ru_RU.UTF-8")), "ru");
        assert_eq!(detect_system_language(Some("en_US.UTF-8")), "en");
    }
}
