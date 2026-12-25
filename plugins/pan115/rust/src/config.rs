//! Plugin-owned YAML configuration (`<CM_PLUGIN_DATA_DIR>/config.yaml`).

use std::fs;
use std::path::{Path, PathBuf};

use rand::RngCore;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayMode {
    #[default]
    Redirect,
    Proxy,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CookieCredentials {
    #[serde(default)]
    pub cookie: String,
    #[serde(default = "default_qr_app")]
    pub qr_app: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct OpenApiCredentials {
    #[serde(default = "default_open_app_id")]
    pub app_id: String,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    /// Unix timestamp in seconds when `access_token` expires.
    #[serde(default)]
    pub token_expires_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibraryUploadRule {
    pub library_id: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_target_dir")]
    pub target_dir: String,
    #[serde(default = "default_true")]
    pub delete_local: bool,
    #[serde(default)]
    pub min_size_bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StrmScheduleRule {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_cache_mode")]
    pub mode: String,
    #[serde(default = "default_zero")]
    pub cloud_cid: String,
    pub cloud_dir: String,
    pub output_dir: String,
    #[serde(default)]
    pub library_id: String,
    #[serde(default)]
    pub root_id: String,
    #[serde(default)]
    pub prune_stale: bool,
    #[serde(default)]
    pub download_subtitles: bool,
    #[serde(default = "default_strm_interval_mins")]
    pub interval_minutes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StrmConfig {
    #[serde(default = "default_public_base_url")]
    pub public_base_url: String,
    #[serde(default)]
    pub play_mode: PlayMode,
    #[serde(default = "default_sign_secret")]
    pub sign_secret: String,
    #[serde(default = "default_link_cache_ttl_secs")]
    pub link_cache_ttl_secs: u64,
    #[serde(default = "default_dir_cache_ttl_secs")]
    pub dir_cache_ttl_secs: u64,
    #[serde(default = "default_media_exts")]
    pub media_exts: Vec<String>,
    #[serde(default = "default_subtitle_exts")]
    pub subtitle_exts: Vec<String>,
    #[serde(default = "default_delete_guard_ratio")]
    pub delete_guard_ratio: f64,
    #[serde(default)]
    pub jump_dirs: Vec<String>,
    #[serde(default)]
    pub download_subtitles: bool,
    #[serde(default = "default_true")]
    pub skip_existing_strm: bool,
}

impl Default for StrmConfig {
    fn default() -> Self {
        Self {
            public_base_url: default_public_base_url(),
            play_mode: PlayMode::Redirect,
            sign_secret: default_sign_secret(),
            link_cache_ttl_secs: default_link_cache_ttl_secs(),
            dir_cache_ttl_secs: default_dir_cache_ttl_secs(),
            media_exts: default_media_exts(),
            subtitle_exts: default_subtitle_exts(),
            delete_guard_ratio: default_delete_guard_ratio(),
            jump_dirs: Vec::new(),
            download_subtitles: false,
            skip_existing_strm: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CheckInConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_checkin_hour")]
    pub hour: u8,
}

impl Default for CheckInConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            hour: default_checkin_hour(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LifeEventsConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_life_app")]
    pub app: String,
    #[serde(default = "default_life_poll_secs")]
    pub poll_interval_secs: u64,
    #[serde(default)]
    pub sync_cloud_dir: String,
    #[serde(default)]
    pub sync_library_id: String,
    #[serde(default)]
    pub sync_root_id: String,
    #[serde(default)]
    pub strm_output_dir: String,
}

impl Default for LifeEventsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            app: default_life_app(),
            poll_interval_secs: default_life_poll_secs(),
            sync_cloud_dir: String::new(),
            sync_library_id: String::new(),
            sync_root_id: String::new(),
            strm_output_dir: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Pan115Config {
    #[serde(default)]
    pub cookie: CookieCredentials,
    #[serde(default)]
    pub open_api: OpenApiCredentials,
    #[serde(default)]
    pub strm: StrmConfig,
    #[serde(default)]
    pub strm_schedules: Vec<StrmScheduleRule>,
    #[serde(default)]
    pub upload_rules: Vec<LibraryUploadRule>,
    #[serde(default)]
    pub checkin: CheckInConfig,
    #[serde(default)]
    pub life_events: LifeEventsConfig,
    #[serde(default = "default_qps")]
    pub qps: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Pan115ConfigSummary {
    pub has_cookie: bool,
    pub cookie_preview: String,
    pub qr_app: String,
    pub open_app_id: String,
    pub has_open_tokens: bool,
    pub open_token_expires_at: i64,
    pub strm: StrmConfigPublic,
    pub strm_schedules: Vec<StrmScheduleRule>,
    pub upload_rules: Vec<LibraryUploadRule>,
    pub checkin: CheckInConfig,
    pub life_events: LifeEventsConfig,
    pub qps: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct StrmConfigPublic {
    pub public_base_url: String,
    pub play_mode: PlayMode,
    pub has_sign_secret: bool,
    pub link_cache_ttl_secs: u64,
    pub dir_cache_ttl_secs: u64,
    pub media_exts: Vec<String>,
    pub subtitle_exts: Vec<String>,
    pub delete_guard_ratio: f64,
    pub jump_dirs: Vec<String>,
    pub download_subtitles: bool,
    pub skip_existing_strm: bool,
}

impl Pan115Config {
    pub fn config_path(data_dir: &Path) -> PathBuf {
        data_dir.join("config.yaml")
    }

    pub fn load_or_create(data_dir: &Path) -> Result<Self, std::io::Error> {
        fs::create_dir_all(data_dir)?;
        let path = Self::config_path(data_dir);
        if !path.exists() {
            let cfg = Self::default_with_secret();
            cfg.save_atomic(data_dir)?;
            return Ok(cfg);
        }
        let raw = fs::read_to_string(&path)?;
        let mut cfg: Self = serde_yaml::from_str(&raw)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if cfg.strm.sign_secret.trim().is_empty() {
            cfg.strm.sign_secret = generate_secret_hex();
            cfg.save_atomic(data_dir)?;
        }
        if cfg.qps <= 0.0 {
            cfg.qps = default_qps();
        }
        Ok(cfg)
    }

    pub fn default_with_secret() -> Self {
        Self {
            cookie: CookieCredentials {
                cookie: String::new(),
                qr_app: default_qr_app(),
            },
            open_api: OpenApiCredentials {
                app_id: default_open_app_id(),
                access_token: String::new(),
                refresh_token: String::new(),
                token_expires_at: 0,
            },
            strm: StrmConfig {
                sign_secret: generate_secret_hex(),
                ..StrmConfig::default()
            },
            strm_schedules: Vec::new(),
            upload_rules: Vec::new(),
            checkin: CheckInConfig::default(),
            life_events: LifeEventsConfig::default(),
            qps: default_qps(),
        }
    }

    pub fn save_atomic(&self, data_dir: &Path) -> Result<(), std::io::Error> {
        fs::create_dir_all(data_dir)?;
        let target = Self::config_path(data_dir);
        let tmp = data_dir.join(format!(".config.yaml.tmp.{}", uuid::Uuid::new_v4()));
        let yaml = serde_yaml::to_string(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(&tmp, yaml)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, &target)?;
        Ok(())
    }

    pub fn public_summary(&self) -> Pan115ConfigSummary {
        let cookie = self.cookie.cookie.trim();
        let preview = if cookie.is_empty() {
            String::new()
        } else if cookie.len() <= 16 {
            "***".into()
        } else {
            format!("{}...{}", &cookie[..8], &cookie[cookie.len() - 6..])
        };
        Pan115ConfigSummary {
            has_cookie: !cookie.is_empty(),
            cookie_preview: preview,
            qr_app: self.cookie.qr_app.clone(),
            open_app_id: self.open_api.app_id.clone(),
            has_open_tokens: !self.open_api.access_token.trim().is_empty()
                || !self.open_api.refresh_token.trim().is_empty(),
            open_token_expires_at: self.open_api.token_expires_at,
            strm: StrmConfigPublic {
                public_base_url: self.strm.public_base_url.clone(),
                play_mode: self.strm.play_mode,
                has_sign_secret: !self.strm.sign_secret.trim().is_empty(),
                link_cache_ttl_secs: self.strm.link_cache_ttl_secs,
                dir_cache_ttl_secs: self.strm.dir_cache_ttl_secs,
                media_exts: self.strm.media_exts.clone(),
                subtitle_exts: self.strm.subtitle_exts.clone(),
                delete_guard_ratio: self.strm.delete_guard_ratio,
                jump_dirs: self.strm.jump_dirs.clone(),
                download_subtitles: self.strm.download_subtitles,
                skip_existing_strm: self.strm.skip_existing_strm,
            },
            strm_schedules: self.strm_schedules.clone(),
            upload_rules: self.upload_rules.clone(),
            checkin: self.checkin.clone(),
            life_events: self.life_events.clone(),
            qps: self.qps,
        }
    }

    pub fn rule_for_library(&self, library_id: &str) -> Option<&LibraryUploadRule> {
        self.upload_rules
            .iter()
            .find(|r| r.enabled && r.library_id == library_id)
    }
}

fn generate_secret_hex() -> String {
    let mut buf = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

fn default_true() -> bool {
    true
}
fn default_qr_app() -> String {
    "android".into()
}
fn default_open_app_id() -> String {
    "100197296".into()
}
fn default_target_dir() -> String {
    "/media".into()
}
fn default_public_base_url() -> String {
    "http://127.0.0.1:18765".into()
}
fn default_sign_secret() -> String {
    String::new()
}
fn default_link_cache_ttl_secs() -> u64 {
    600
}
fn default_dir_cache_ttl_secs() -> u64 {
    3600
}
fn default_cache_mode() -> String {
    "cache".into()
}
fn default_zero() -> String {
    "0".into()
}
fn default_strm_interval_mins() -> u64 {
    120
}
fn default_media_exts() -> Vec<String> {
    [
        "mkv", "mp4", "avi", "mov", "wmv", "flv", "ts", "m2ts", "rmvb", "iso", "webm",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}
fn default_subtitle_exts() -> Vec<String> {
    ["srt", "ass", "ssa", "sub", "vtt"]
        .into_iter()
        .map(str::to_string)
        .collect()
}
fn default_delete_guard_ratio() -> f64 {
    0.3
}
fn default_checkin_hour() -> u8 {
    8
}
fn default_life_app() -> String {
    "web".into()
}
fn default_life_poll_secs() -> u64 {
    300
}
fn default_qps() -> f64 {
    1.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_creates_secret_and_masks_cookie() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = Pan115Config::load_or_create(dir.path()).unwrap();
        assert_eq!(cfg.strm.sign_secret.len(), 64);
        cfg.cookie.cookie = "UID=123456_A1_111; CID=abcdef; SEID=999999".into();
        cfg.upload_rules.push(LibraryUploadRule {
            library_id: "lib-1".into(),
            enabled: true,
            target_dir: "/movies".into(),
            delete_local: true,
            min_size_bytes: 0,
        });
        cfg.save_atomic(dir.path()).unwrap();

        let reloaded = Pan115Config::load_or_create(dir.path()).unwrap();
        assert_eq!(reloaded.cookie.cookie, cfg.cookie.cookie);
        assert_eq!(reloaded.strm.sign_secret, cfg.strm.sign_secret);
        assert!(reloaded.rule_for_library("lib-1").is_some());

        let summary = reloaded.public_summary();
        assert!(summary.has_cookie);
        assert!(!summary.cookie_preview.contains("CID=abcdef"));
        assert!(summary.strm.has_sign_secret);
    }
}
