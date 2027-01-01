use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::client::normalize_server_url;
use crate::errors::{ClientError, ClientResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
    #[serde(rename = "rose-white")]
    RoseWhite,
    #[serde(rename = "rose-black")]
    RoseBlack,
}

impl ThemePref {
    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light | Self::RoseWhite => false,
            Self::Dark | Self::RoseBlack => true,
        }
    }

    pub fn is_rose(self) -> bool {
        matches!(self, Self::RoseWhite | Self::RoseBlack)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LanguagePref {
    #[default]
    Auto,
    En,
    Ru,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SavedAccount {
    pub server: String,
    pub user: uuid::Uuid,
    pub username: String,
    pub token: String,
}
impl std::fmt::Debug for SavedAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SavedAccount(..)")
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConfigState {
    #[default]
    Normal,
    Recovered,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileButtonGrant {
    pub server: String,
    pub user: uuid::Uuid,
    pub bot: uuid::Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(skip)]
    pub state: ConfigState,
    #[serde(default = "default_server_url")]
    pub server_url: String,
    #[serde(default)]
    pub language: LanguagePref,
    #[serde(default)]
    pub theme: ThemePref,
    #[serde(default = "default_preset")]
    pub screen_preset: String,
    #[serde(default = "default_screen_fps")]
    pub screen_fps: u32,
    #[serde(default = "default_true")]
    pub studio_audio: bool,
    #[serde(default = "default_audio_bitrate")]
    pub audio_bitrate_kbps: u32,
    #[serde(default)]
    pub noise_suppression: bool,
    #[serde(default)]
    pub noise_suppression_level: u8,
    #[serde(default)]
    pub click_suppression: bool,
    #[serde(default)]
    pub noise_percent: Option<u8>,
    #[serde(default)]
    pub click_percent: Option<u8>,
    #[serde(default = "default_delay")]
    pub test_delay: u16,
    #[serde(default = "default_cue_volume")]
    pub cue_volume: u8,
    #[serde(default = "default_true")]
    pub message_sound_enabled: bool,
    #[serde(default)]
    pub message_sound: u8,
    #[serde(default = "default_cue_volume")]
    pub message_sound_volume: u8,
    #[serde(default)]
    pub input_device: String,
    #[serde(default)]
    pub output_device: String,
    #[serde(default)]
    pub camera_id: String,
    #[serde(default)]
    pub camera_settings: std::collections::BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub dev_visible: bool,
    #[serde(default = "default_true")]
    pub external_images: bool,
    #[serde(default)]
    pub auto_pip: bool,
    #[serde(default)]
    pub pip_corner: u8,
    #[serde(default = "pip_width")]
    pub pip_width: u16,
    #[serde(default = "pip_height")]
    pub pip_height: u16,
    #[serde(default = "default_mic_volume")]
    pub mic_volume: u8,
    #[serde(default = "default_call_volume")]
    pub call_volume: u16,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: f32,
    #[serde(default)]
    pub sidebar_resized: bool,
    #[serde(default)]
    pub settings_nav_width: Option<f32>,
    #[serde(default = "default_call_stage_height")]
    pub call_stage_height: f32,
    #[serde(default)]
    pub accent_color: Option<String>,
    #[serde(default)]
    pub bubble_out_color: Option<String>,
    #[serde(default)]
    pub bubble_in_color: Option<String>,
    #[serde(default)]
    pub attachment_color: Option<String>,
    #[serde(default)]
    pub material_you: bool,
    #[serde(default)]
    pub material_seed: Option<String>,
    #[serde(default = "default_preview_lines")]
    pub preview_lines: u8,
    #[serde(default = "default_true")]
    pub notifications_enabled: bool,
    #[serde(default)]
    pub notification_preview: u8,
    #[serde(default)]
    pub saved_username: String,
    #[serde(default)]
    pub active_user: Option<uuid::Uuid>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub accounts: Vec<SavedAccount>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_button_grants: Vec<FileButtonGrant>,
}

fn default_delay() -> u16 {
    500
}
fn pip_width() -> u16 {
    640
}
fn pip_height() -> u16 {
    360
}
fn default_server_url() -> String {
    "https://seika.example.com".to_string()
}

fn default_preset() -> String {
    "high".to_string()
}

fn default_screen_fps() -> u32 {
    120
}

fn default_true() -> bool {
    true
}

fn default_audio_bitrate() -> u32 {
    510
}

fn default_mic_volume() -> u8 {
    100
}

fn default_call_volume() -> u16 {
    100
}

fn default_sidebar_width() -> f32 {
    362.0
}

pub const fn default_call_stage_height() -> f32 {
    340.0
}

fn default_preview_lines() -> u8 {
    1
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            state: ConfigState::Normal,
            server_url: default_server_url(),
            language: LanguagePref::Auto,
            theme: ThemePref::System,
            screen_preset: default_preset(),
            screen_fps: default_screen_fps(),
            studio_audio: true,
            audio_bitrate_kbps: default_audio_bitrate(),
            noise_suppression: false,
            noise_suppression_level: 0,
            click_suppression: false,
            noise_percent: None,
            click_percent: None,
            test_delay: default_delay(),
            cue_volume: 50,
            message_sound_enabled: true,
            message_sound: 0,
            message_sound_volume: 50,
            input_device: String::new(),
            output_device: String::new(),
            camera_id: String::new(),
            camera_settings: Default::default(),
            dev_visible: false,
            external_images: true,
            auto_pip: false,
            pip_corner: 0,
            pip_width: pip_width(),
            pip_height: pip_height(),
            mic_volume: default_mic_volume(),
            call_volume: default_call_volume(),
            sidebar_width: default_sidebar_width(),
            sidebar_resized: false,
            settings_nav_width: None,
            call_stage_height: default_call_stage_height(),
            accent_color: None,
            bubble_out_color: None,
            bubble_in_color: None,
            attachment_color: None,
            material_you: false,
            material_seed: None,
            preview_lines: default_preview_lines(),
            notifications_enabled: true,
            notification_preview: 0,
            saved_username: String::new(),
            active_user: None,
            refresh_token: None,
            accounts: vec![],
            file_button_grants: vec![],
        }
    }
}

impl AppConfig {
    pub fn sidebar_for_window(&self, width: f32) -> f32 {
        // Older versions saved the factory width even when the divider was never moved.
        let preferred = if self.sidebar_resized || self.sidebar_width != default_sidebar_width() {
            self.sidebar_width.clamp(220., 520.)
        } else if width <= 865. {
            (width * 0.37).clamp(282., 315.)
        } else {
            (width * 0.28).clamp(312., 500.)
        };
        preferred.min((width * 0.45).max(220.)).round()
    }

    pub fn resize_sidebar(&mut self, requested: f32, width: f32) -> f32 {
        self.sidebar_resized = true;
        self.sidebar_width = requested;
        self.sidebar_width = self.sidebar_for_window(width);
        self.sidebar_width
    }

    pub fn uses_material_you(&self) -> bool {
        self.material_you && !self.theme.is_rose()
    }

    // Older clients saved 25% steps or a single toggle.
    pub fn suppression_percentages(&self) -> (u8, u8) {
        let legacy = if self.noise_suppression_level > 0 {
            self.noise_suppression_level.min(4) * 25
        } else if self.noise_suppression {
            50
        } else {
            0
        };
        (
            self.noise_percent.unwrap_or(legacy).min(100),
            self.click_percent
                .unwrap_or(if self.click_suppression { 100 } else { 0 })
                .min(100),
        )
    }

    pub fn set_server_url(&mut self, raw: &str) {
        let Ok(next) = normalize_server_url(raw) else {
            return;
        };
        if self.server_url != next {
            self.park_active();
            self.server_url = next;
        }
    }

    pub fn park_active(&mut self) {
        let Some(token) = self.refresh_token.take().filter(|s| !s.trim().is_empty()) else {
            return;
        };
        // Old settings had no active user ID until the first successful renewal.
        let user = self.active_user.take().unwrap_or_default();
        self.accounts.retain(|a| {
            a.server != self.server_url
                || if user.is_nil() {
                    a.username != self.saved_username
                } else {
                    a.user != user
                }
        });
        self.accounts.push(SavedAccount {
            server: self.server_url.clone(),
            user,
            username: std::mem::take(&mut self.saved_username),
            token,
        });
    }

    pub fn config_path() -> PathBuf {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join(crate::APP_ID).join("config.json")
    }

    pub fn load() -> Self {
        Self::load_preserving(&Self::config_path())
    }

    fn load_preserving(path: &Path) -> Self {
        let blocked = || Self {
            state: ConfigState::Blocked,
            ..Self::default()
        };
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(_) => return blocked(),
        };
        if let Ok(config) = Self::decode(&bytes) {
            return config;
        }

        // Only the recovery file may change while the original is damaged.
        let mut config = match fs::read(path.with_file_name("config.recovery.json")) {
            Ok(raw) => match Self::decode(&raw) {
                Ok(config) => config,
                Err(_) => return blocked(),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::recover_fields(&bytes),
            Err(_) => return blocked(),
        };
        config.state = ConfigState::Recovered;
        config
    }

    fn decode(bytes: &[u8]) -> ClientResult<Self> {
        let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| {
            ClientError::new("SEIKA-DESK-5001", format!("parse config failed: {e}"))
        })?;
        let has_server = raw.get("server_url").is_some();
        if !raw.is_object() {
            return Err(ClientError::new("SEIKA-DESK-5001", "Invalid preferences"));
        }
        let mut config: Self = serde_json::from_value(raw).map_err(|e| {
            ClientError::new("SEIKA-DESK-5001", format!("parse config failed: {e}"))
        })?;
        if let Ok(server) = normalize_server_url(&config.server_url) {
            config.server_url = server;
        } else if config.refresh_token.is_some() {
            return Err(ClientError::new(
                "SEIKA-DESK-5001",
                "Invalid session server",
            ));
        }
        if !has_server && config.refresh_token.is_some() {
            return Err(ClientError::new(
                "SEIKA-DESK-5001",
                "Missing session server",
            ));
        }
        for account in &mut config.accounts {
            if let Ok(server) = normalize_server_url(&account.server) {
                account.server = server;
            }
        }
        Ok(config)
    }

    fn recover_fields(bytes: &[u8]) -> Self {
        let Ok(serde_json::Value::Object(mut fields)) = serde_json::from_slice(bytes) else {
            return Self::default();
        };
        if let Some(serde_json::Value::Array(accounts)) = fields.get_mut("accounts") {
            accounts.retain(|a| serde_json::from_value::<SavedAccount>(a.clone()).is_ok());
        }
        fields.retain(|key, value| {
            serde_json::from_value::<Self>(serde_json::json!({(key):value})).is_ok()
        });
        if fields
            .get("server_url")
            .and_then(|v| v.as_str())
            .and_then(|s| normalize_server_url(s).ok())
            .is_none()
        {
            fields.remove("refresh_token");
            fields.remove("active_user");
        }
        serde_json::to_vec(&fields)
            .ok()
            .and_then(|raw| Self::decode(&raw).ok())
            .unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> ClientResult<Self> {
        let raw = fs::read(path)
            .map_err(|e| ClientError::new("SEIKA-DESK-5001", format!("read config failed: {e}")))?;
        Self::decode(&raw)
    }

    pub fn save(&self) -> ClientResult<()> {
        self.save_to(&Self::config_path())
    }

    fn save_to(&self, path: &Path) -> ClientResult<()> {
        let path = match self.state {
            ConfigState::Normal => path.to_owned(),
            ConfigState::Recovered => path.with_file_name("config.recovery.json"),
            ConfigState::Blocked => {
                return Err(ClientError::new(
                    "SEIKA-DESK-5001",
                    "Preferences are read-only",
                ));
            }
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                ClientError::new("SEIKA-DESK-5001", format!("create config dir failed: {e}"))
            })?;
        }
        let raw = serde_json::to_string_pretty(self).map_err(|e| {
            ClientError::new("SEIKA-DESK-5001", format!("serialize config failed: {e}"))
        })?;
        {
            use std::io::Write;
            let write = || -> std::io::Result<()> {
                let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
                file.write_all(raw.as_bytes())?;
                file.as_file().sync_all()?;
                file.persist(&path)?;
                Ok(())
            };
            write()
        }
        .map_err(|e| ClientError::new("SEIKA-DESK-5001", format!("write config failed: {e}")))
    }
}

fn default_cue_volume() -> u8 {
    50
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changing_server_preserves_but_never_reuses_previous_session() {
        let id = uuid::Uuid::now_v7();
        let mut cfg = AppConfig {
            server_url: "https://first.example".into(),
            saved_username: "alice".into(),
            refresh_token: Some("first".into()),
            active_user: Some(id),
            ..Default::default()
        };
        cfg.set_server_url("HTTPS://FIRST.EXAMPLE/");
        assert_eq!(cfg.refresh_token.as_deref(), Some("first"));
        cfg.set_server_url("https://second.example");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        cfg.save_to(&path).unwrap();
        let cfg = AppConfig::load_preserving(&path);
        assert!(cfg.active_user.is_none() && cfg.refresh_token.is_none());
        assert_eq!(cfg.accounts[0].server, "https://first.example");
        assert_eq!(cfg.accounts[0].user, id);
    }

    #[test]
    fn recoverable_settings_keep_accounts_and_protect_original_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let original = serde_json::json!({
            "server_url": "HTTPS://first.example", "saved_username": "alice", "refresh_token": "first",
            "accounts": [{"user": uuid::Uuid::now_v7(),"username":"bob","token":"second","server":"https://two.example"},{}],
            "theme":"future-theme"
        }).to_string();
        fs::write(&path, &original).unwrap();
        let mut cfg = AppConfig::load_preserving(&path);
        assert_eq!(cfg.state, ConfigState::Recovered);
        assert_eq!(cfg.accounts.len(), 1);
        assert_eq!(cfg.saved_username, "alice");
        assert_eq!(cfg.refresh_token.as_deref(), Some("first"));
        cfg.theme = ThemePref::Dark;
        cfg.save_to(&path).unwrap();
        let next = AppConfig::load_preserving(&path);
        assert_eq!(next.theme, ThemePref::Dark);
        assert_eq!(next.accounts[0].username, "bob");
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }

    #[test]
    fn corrupt_and_unreadable_files_never_accept_destructive_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        assert_eq!(AppConfig::load_preserving(&path).state, ConfigState::Normal);
        assert!(
            AppConfig::load_preserving(dir.path())
                .save_to(dir.path())
                .is_err()
        );
        fs::write(&path, r#"{"refresh_token":"unbound"}"#).unwrap();
        let cfg = AppConfig::load_preserving(&path);
        assert!(cfg.refresh_token.is_none());
        assert_eq!(cfg.state, ConfigState::Recovered);
        fs::write(&path, b"{").unwrap();
        fs::write(path.with_file_name("config.recovery.json"), b"{").unwrap();
        let cfg = AppConfig::load_preserving(&path);
        assert_eq!(cfg.state, ConfigState::Blocked);
        assert!(cfg.save_to(&path).is_err());
        assert_eq!(fs::read(path).unwrap(), b"{");
    }

    #[test]
    fn sidebar_adapts_without_overwriting_a_manual_width() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.sidebar_for_window(1344.), 376.);
        assert_eq!(cfg.sidebar_for_window(1500.), 420.);
        assert_eq!(cfg.sidebar_for_window(760.), 282.);
        cfg.sidebar_width = 480.;
        assert_eq!(cfg.sidebar_for_window(760.), 342.);
        assert_eq!(cfg.sidebar_for_window(1344.), 480.);
    }
    #[test]
    fn dragging_through_the_legacy_width_does_not_restore_auto_sizing() {
        let mut cfg = AppConfig::default();
        for width in [361., 362., 363., 362.] {
            assert_eq!(cfg.resize_sidebar(width, 1344.), width);
        }
        let mut saved: AppConfig =
            serde_json::from_value(serde_json::to_value(cfg).unwrap()).unwrap();
        assert_eq!(saved.sidebar_for_window(1500.), 362.);
        assert_eq!(saved.resize_sidebar(600., 760.), 342.);
        assert_eq!(saved.resize_sidebar(180., 760.), 220.);
    }
    #[test]
    fn legacy_session_survives_adding_another_account() {
        let mut cfg: AppConfig = serde_json::from_value(
            serde_json::json!({"server_url":"https://one.example","refresh_token":"active"}),
        )
        .unwrap();
        assert!(cfg.accounts.is_empty());
        cfg.accounts.push(SavedAccount {
            server: "https://two.example".into(),
            user: uuid::Uuid::now_v7(),
            username: "demo".into(),
            token: "standby".into(),
        });
        let loaded: AppConfig = serde_json::from_slice(&serde_json::to_vec(&cfg).unwrap()).unwrap();
        assert_eq!(loaded.refresh_token.as_deref(), Some("active"));
        assert_eq!(loaded.accounts[0].token, "standby");
    }
    #[test]
    fn old_audio_preferences_and_new_defaults_survive_restart() {
        let mut cfg:AppConfig=serde_json::from_value(serde_json::json!({"server_url":"","noise_suppression_level":1,"click_suppression":true})).unwrap();
        assert_eq!(cfg.suppression_percentages(), (25, 100));
        assert!(cfg.external_images && !cfg.auto_pip && !cfg.dev_visible);
        assert!(cfg.notifications_enabled && cfg.notification_preview == 0);
        assert_eq!(cfg.cue_volume, 50);
        assert!(cfg.message_sound_enabled && cfg.message_sound == 0);
        assert_eq!(cfg.message_sound_volume, 50);
        cfg.input_device = "pw:test-in".into();
        cfg.output_device = "pw:test-out".into();
        cfg.camera_id = "usb-1234-abcd-serial".into();
        cfg.camera_settings.insert(
            cfg.camera_id.clone(),
            serde_json::json!({"mirror":true,"crop":[0.0,0.125,1.0,0.75]}),
        );
        cfg.cue_volume = 27;
        cfg.dev_visible = true;
        cfg.noise_percent = Some(37);
        cfg.click_percent = Some(0);
        let restored: AppConfig =
            serde_json::from_slice(&serde_json::to_vec(&cfg).unwrap()).unwrap();
        assert!(restored.dev_visible);
        assert_eq!(restored.camera_id, cfg.camera_id);
        assert_eq!(restored.camera_settings, cfg.camera_settings);
        assert_eq!(restored.input_device, cfg.input_device);
        assert_eq!(restored.output_device, cfg.output_device);
        assert_eq!(restored.cue_volume, 27);
        assert_eq!(restored.suppression_percentages(), (37, 0));
    }
}
