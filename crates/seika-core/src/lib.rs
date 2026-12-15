pub mod client;
pub mod config;
pub mod errors;
pub mod i18n;
pub mod models;

#[cfg(test)]
mod tests {
    use super::config::{AppConfig, LanguagePref, ThemePref};
    use super::i18n::{Catalog, detect_system_language};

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
