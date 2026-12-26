//! Background workers and shared application state for `cm.pan115`.

pub mod bulk_strm;
pub mod cache_dir;
pub mod checkin;
pub mod fast_strm;
pub mod life_events;
pub mod strm_scheduler;
pub mod tree_sync;
pub mod upload;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crawler_process_plugin_sdk::{
    ActionAckRequest, ActionHub, ActionStore, LibraryRoots, ListenTarget, PluginAction,
    PluginRuntimeEnv,
};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use tokio::sync::{RwLock, broadcast};
use url::Url;

use crate::config::Pan115Config;
use crate::driver::UnifiedDriver;
use crate::driver::open_api::{OpenTokenState, TokenRefreshedCallback};
use crate::log_buffer::{LogBuffer, LogLevelControl};
use crate::store::{CatalogDb, StateDb, UploadJobRecord};
use cache_dir::DirCacheManager;

type HmacSha256 = Hmac<Sha256>;

/// `ActionStore` implementation backed directly by `pan115_state.db`.
pub struct SqliteActionStore {
    state_db: StateDb,
}

impl SqliteActionStore {
    pub fn new(state_db: StateDb) -> Self {
        Self { state_db }
    }
}

impl ActionStore for SqliteActionStore {
    fn push(&self, action: PluginAction) {
        if let Err(err) = self.state_db.record_action(&action, now_ms()) {
            tracing::error!(action_id = %action.action_id(), error = %err, "持久化宿主动作失败");
        }
    }

    fn pending(&self, limit: usize) -> Vec<PluginAction> {
        match self.state_db.list_unacked_actions() {
            Ok(mut items) => {
                items.truncate(limit);
                items
            }
            Err(err) => {
                tracing::error!(error = %err, "读取待确认宿主动作失败");
                Vec::new()
            }
        }
    }

    fn ack(&self, action_id: &str, ack: &ActionAckRequest) -> bool {
        let outcome = match ack.outcome {
            crawler_process_plugin_sdk::ActionAckOutcome::Applied => "applied",
            crawler_process_plugin_sdk::ActionAckOutcome::Duplicate => "duplicate",
            crawler_process_plugin_sdk::ActionAckOutcome::Rejected => "rejected",
        };
        let exists = self
            .state_db
            .list_unacked_actions()
            .map(|items| items.iter().any(|a| a.action_id() == action_id))
            .unwrap_or(false);
        if !exists {
            return false;
        }
        match self
            .state_db
            .ack_action(action_id, outcome, ack.detail.as_deref(), now_ms())
        {
            Ok(()) => true,
            Err(err) => {
                tracing::error!(action_id = %action_id, error = %err, "确认宿主动作失败");
                false
            }
        }
    }
}

/// Shared runtime state passed to axum routers and background tasks.
#[derive(Clone)]
pub struct AppState {
    pub env: PluginRuntimeEnv,
    pub config: Arc<RwLock<Pan115Config>>,
    pub library_roots: Arc<RwLock<Vec<LibraryRoots>>>,
    pub catalog_db: CatalogDb,
    pub state_db: StateDb,
    pub driver: Arc<UnifiedDriver>,
    pub dir_cache: Arc<DirCacheManager>,
    pub action_hub: ActionHub,
    pub upload_tx: broadcast::Sender<UploadJobRecord>,
    pub active_jobs: Arc<AtomicU64>,
    pub draining: Arc<AtomicBool>,
    /// Temporary PKCE code verifiers indexed by `uid`.
    pub open_qr_verifiers: Arc<RwLock<HashMap<String, String>>>,
    /// Temporary QR app targets indexed by `uid` for cookie login.
    pub cookie_qr_apps: Arc<RwLock<HashMap<String, String>>>,
    /// In-memory structured tracing ring buffer for the plugin UI logs tab.
    pub log_buffer: LogBuffer,
    /// Dynamic runtime log level handle for `tracing_subscriber`.
    pub log_level: LogLevelControl,
}

impl AppState {
    pub async fn init(env: PluginRuntimeEnv) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Self::init_with_logging(env, LogBuffer::default(), LogLevelControl::default()).await
    }

    pub async fn init_with_logs(
        env: PluginRuntimeEnv,
        log_buffer: LogBuffer,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Self::init_with_logging(env, log_buffer, LogLevelControl::default()).await
    }

    pub async fn init_with_logging(
        env: PluginRuntimeEnv,
        log_buffer: LogBuffer,
        log_level: LogLevelControl,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let listen_base = match &env.listen {
            ListenTarget::Tcp(addr) => {
                let ip = if addr.ip().is_unspecified() {
                    "127.0.0.1".to_string()
                } else {
                    addr.ip().to_string()
                };
                format!("http://{ip}:{}", addr.port())
            }
            ListenTarget::Unix(_) => std::env::var("CM_HOST_PUBLIC_BASE_URL")
                .ok()
                .map(|s| s.trim().trim_end_matches('/').to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "http://127.0.0.1:18765".into()),
        };
        let cfg = Pan115Config::load_or_create_with_base(&env.data_dir, &listen_base)?;
        let catalog_db = CatalogDb::open(&env.data_dir)?;
        let state_db = StateDb::open(&env.data_dir)?;
        if let Ok(interrupted) = state_db.mark_interrupted_strm_tasks(now_ms())
            && interrupted > 0
        {
            tracing::warn!(
                count = interrupted,
                "检测到上次未完成的 STRM 同步任务，已标记为中断失败"
            );
        }
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .pool_max_idle_per_host(8)
            .build()?;
        let driver = Arc::new(UnifiedDriver::new(client));
        let action_store = Arc::new(SqliteActionStore::new(state_db.clone()));
        let action_hub = ActionHub::new(action_store);
        let (upload_tx, _) = broadcast::channel(128);
        let library_roots = Arc::new(RwLock::new(env.library_roots.clone()));
        let state = Self {
            env,
            config: Arc::new(RwLock::new(cfg.clone())),
            library_roots,
            catalog_db,
            state_db,
            driver,
            dir_cache: Arc::new(DirCacheManager::new()),
            action_hub,
            upload_tx,
            active_jobs: Arc::new(AtomicU64::new(0)),
            draining: Arc::new(AtomicBool::new(false)),
            open_qr_verifiers: Arc::new(RwLock::new(HashMap::new())),
            cookie_qr_apps: Arc::new(RwLock::new(HashMap::new())),
            log_buffer,
            log_level,
        };
        let cb = state.open_token_refreshed_callback();
        state.driver.reload_from_config(&cfg, Some(cb)).await;
        Ok(state)
    }

    pub fn open_token_refreshed_callback(&self) -> TokenRefreshedCallback {
        let config = self.config.clone();
        let data_dir = self.env.data_dir.clone();
        Arc::new(move |tokens: OpenTokenState| {
            let config = config.clone();
            let data_dir = data_dir.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let mut guard = config.write().await;
                    guard.open_api.access_token = tokens.access_token;
                    guard.open_api.refresh_token = tokens.refresh_token;
                    guard.open_api.token_expires_at = tokens.expires_at;
                    if let Err(err) = guard.save_atomic(&data_dir) {
                        tracing::error!(error = %err, "持久化刷新后的 Open API Token 失败");
                    }
                });
            }
        })
    }

    pub async fn save_and_reload_config(&self, next: Pan115Config) -> Result<(), std::io::Error> {
        next.save_atomic(&self.env.data_dir)?;
        *self.config.write().await = next.clone();
        let cb = self.open_token_refreshed_callback();
        self.driver.reload_from_config(&next, Some(cb)).await;
        Ok(())
    }

    pub fn enqueue_action(&self, action: PluginAction) {
        self.action_hub.enqueue(action);
    }

    pub fn track_job(&self) -> ActiveJobGuard {
        self.active_jobs.fetch_add(1, Ordering::Relaxed);
        ActiveJobGuard(self.active_jobs.clone())
    }

    pub fn resolve_local_path(
        &self,
        roots: &[LibraryRoots],
        library_id: &str,
        root_id: Option<&str>,
        relative_path: &str,
        explicit_local: Option<&str>,
    ) -> Option<PathBuf> {
        if let Some(p) = explicit_local.filter(|s| !s.trim().is_empty()) {
            return Some(PathBuf::from(p));
        }
        let lib = roots.iter().find(|r| r.library_id == library_id)?;
        let entry = match root_id.filter(|s| !s.trim().is_empty()) {
            Some(rid) => lib.roots.iter().find(|e| e.root_id == rid),
            None => lib.roots.first(),
        }?;
        Some(entry.path.join(relative_path.trim_start_matches('/')))
    }

    pub fn allowed_writable_dirs(&self) -> Vec<PathBuf> {
        self.env
            .writable_dirs
            .values()
            .flat_map(|v| v.iter().cloned())
            .collect()
    }

    pub fn runtime_mode(&self) -> &'static str {
        match self.env.listen {
            ListenTarget::Tcp(_) => "standalone",
            ListenTarget::Unix(_) => "host",
        }
    }

    pub fn suggested_public_base_url(&self) -> String {
        match &self.env.listen {
            ListenTarget::Tcp(addr) => {
                let ip = if addr.ip().is_unspecified() {
                    "127.0.0.1".to_string()
                } else {
                    addr.ip().to_string()
                };
                format!("http://{ip}:{}", addr.port())
            }
            ListenTarget::Unix(_) => std::env::var("CM_HOST_PUBLIC_BASE_URL")
                .ok()
                .map(|s| s.trim().trim_end_matches('/').to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "http://127.0.0.1:18765".into()),
        }
    }
}

pub struct ActiveJobGuard(Arc<AtomicU64>);

impl Drop for ActiveJobGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn compute_strm_sig(secret: &str, pick_code: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .expect("HMAC accepts keys of any length");
    mac.update(pick_code.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

pub fn verify_strm_sig(secret: &str, pick_code: &str, provided_hex: &str) -> bool {
    if secret.trim().is_empty() || pick_code.trim().is_empty() {
        return false;
    }
    let Ok(provided) = hex::decode(provided_hex.trim()) else {
        return false;
    };
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .expect("HMAC accepts keys of any length");
    mac.update(pick_code.as_bytes());
    mac.verify_slice(&provided).is_ok()
}

pub fn build_strm_url(public_base_url: &str, plugin_id: &str, secret: &str, pick_code: &str) -> String {
    let base = public_base_url.trim().trim_end_matches('/');
    let sig = compute_strm_sig(secret, pick_code);
    let encoded_pc = url::form_urlencoded::byte_serialize(pick_code.as_bytes()).collect::<String>();
    let raw = format!("{base}/api/v1/plugins/{plugin_id}/public/play/{encoded_pc}?sig={sig}");
    if Url::parse(&raw).is_ok() {
        raw
    } else {
        format!("http://127.0.0.1:18765/api/v1/plugins/{plugin_id}/public/play/{encoded_pc}?sig={sig}")
    }
}

pub fn build_strm_path_url(
    public_base_url: &str,
    plugin_id: &str,
    secret: &str,
    cloud_path: &str,
) -> String {
    let norm = format!("/{}", cloud_path.trim().trim_matches('/'));
    let base = public_base_url.trim().trim_end_matches('/');
    let sig = compute_strm_sig(secret, &norm);
    let encoded_path = url::form_urlencoded::byte_serialize(norm.as_bytes()).collect::<String>();
    let raw = format!("{base}/api/v1/plugins/{plugin_id}/public/play/_path?path={encoded_path}&sig={sig}");
    if Url::parse(&raw).is_ok() {
        raw
    } else {
        format!("http://127.0.0.1:18765/api/v1/plugins/{plugin_id}/public/play/_path?path={encoded_path}&sig={sig}")
    }
}

/// Canonicalize `candidate` (or its nearest existing ancestor) and verify it lies inside `allowed_dirs`.
pub fn ensure_within_allowed_dirs(candidate: &Path, allowed_dirs: &[PathBuf]) -> Result<PathBuf, String> {
    if allowed_dirs.is_empty() {
        // Standalone mode without host-enforced writable dir slots.
        return Ok(candidate.to_path_buf());
    }
    let normalized_candidate = normalize_lexically(candidate)?;
    let canon_candidate = canonicalize_with_missing_tail(&normalized_candidate)?;
    for root in allowed_dirs {
        let Ok(canon_root) = std::fs::canonicalize(root) else {
            continue;
        };
        if canon_candidate == canon_root || canon_candidate.starts_with(&canon_root) {
            return Ok(canon_candidate);
        }
    }
    Err(format!(
        "output directory {} is outside authorized writable directories",
        candidate.display()
    ))
}

fn normalize_lexically(path: &Path) -> Result<PathBuf, String> {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::ParentDir => return Err("path traversal ('..') is not allowed".into()),
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    Ok(out)
}

fn canonicalize_with_missing_tail(path: &Path) -> Result<PathBuf, String> {
    let mut tail = Vec::new();
    let mut cur = path;
    while !cur.exists() {
        let name = cur
            .file_name()
            .ok_or_else(|| format!("cannot resolve path {}", path.display()))?;
        tail.push(name.to_os_string());
        cur = cur
            .parent()
            .ok_or_else(|| format!("cannot resolve parent of {}", path.display()))?;
    }
    let mut base = std::fs::canonicalize(cur)
        .map_err(|e| format!("failed to canonicalize {}: {e}", cur.display()))?;
    for part in tail.into_iter().rev() {
        base.push(part);
    }
    Ok(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strm_hmac_signature_roundtrip_and_rejects_tampering() {
        let secret = "deadbeef0123456789";
        let sig = compute_strm_sig(secret, "pc_abc");
        assert!(verify_strm_sig(secret, "pc_abc", &sig));
        assert!(!verify_strm_sig(secret, "pc_other", &sig));
        assert!(!verify_strm_sig(secret, "pc_abc", "0000"));
        assert!(!verify_strm_sig("", "pc_abc", &sig));

        let url = build_strm_path_url("http://127.0.0.1:18765", "cm.pan115", secret, "/test/Show/E01.mkv");
        let parsed = Url::parse(&url).unwrap();
        assert_eq!(parsed.path(), "/api/v1/plugins/cm.pan115/public/play/_path");
        let qpath = parsed.query_pairs().find(|(k, _)| k == "path").unwrap().1;
        let qsig = parsed.query_pairs().find(|(k, _)| k == "sig").unwrap().1;
        assert_eq!(qpath, "/test/Show/E01.mkv");
        assert!(verify_strm_sig(secret, &qpath, &qsig));
    }

    #[test]
    fn ensure_within_allowed_dirs_blocks_escape() {
        let root = tempfile::tempdir().unwrap();
        let ok_dir = root.path().join("sub/strm");
        assert!(ensure_within_allowed_dirs(&ok_dir, &[root.path().to_path_buf()]).is_ok());
        assert!(
            ensure_within_allowed_dirs(
                &root.path().join("../escape"),
                &[root.path().to_path_buf()]
            )
            .is_err()
        );
    }
}
