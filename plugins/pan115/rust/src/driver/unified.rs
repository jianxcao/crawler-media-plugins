//! Unified 115 driver combining optional Cookie and Open API channels + UA-keyed LinkCache.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::RwLock;

use super::cookie::share::{OfflineTaskResult, ShareFile};
use super::cookie::{CookieDriver, appver};
use super::open_api::{OpenApiDriver, OpenTokenState, TokenRefreshedCallback};
use super::rate_limit::HostRateLimiter;
use super::{
    CheckInOutcome, CloudObject, DownloadLink, DriverError, LifeEventPage, SpaceInfo, UploadOutcome,
};
use crate::config::Pan115Config;
use crate::store::CloudEntry;

#[derive(Clone, Debug, Serialize)]
pub struct CapabilitySummary {
    pub has_cookie: bool,
    pub has_open_api: bool,
    pub can_upload: bool,
    pub can_download: bool,
    pub can_browse: bool,
    pub can_checkin: bool,
    pub can_life_events: bool,
    pub can_share: bool,
    pub can_offline: bool,
    pub checkin_note: String,
    pub life_events_note: String,
}

#[derive(Clone)]
struct CachedLink {
    link: DownloadLink,
    expires_at: Instant,
}

#[derive(Default)]
pub struct LinkCache {
    map: RwLock<HashMap<String, CachedLink>>,
}

impl LinkCache {
    fn key(pick_code: &str, client_ua: &str) -> String {
        let ua_hash = hex::encode(Sha256::digest(client_ua.as_bytes()));
        format!("{pick_code}:{}", &ua_hash[..16])
    }

    pub async fn get(&self, pick_code: &str, client_ua: &str) -> Option<DownloadLink> {
        let key = Self::key(pick_code, client_ua);
        let guard = self.map.read().await;
        let entry = guard.get(&key)?;
        if Instant::now() < entry.expires_at {
            Some(entry.link.clone())
        } else {
            None
        }
    }

    pub async fn put(&self, pick_code: &str, client_ua: &str, link: DownloadLink, ttl: Duration) {
        let key = Self::key(pick_code, client_ua);
        self.map.write().await.insert(
            key,
            CachedLink {
                link,
                expires_at: Instant::now() + ttl,
            },
        );
    }

    pub async fn clear(&self) {
        self.map.write().await.clear();
    }
}

pub struct UnifiedDriver {
    pub client: Client,
    cookie: RwLock<Option<Arc<CookieDriver>>>,
    open_api: RwLock<Option<Arc<OpenApiDriver>>>,
    pub link_cache: Arc<LinkCache>,
    pub rate_limiter: Arc<HostRateLimiter>,
    link_ttl: RwLock<Duration>,
}

impl UnifiedDriver {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            cookie: RwLock::new(None),
            open_api: RwLock::new(None),
            link_cache: Arc::new(LinkCache::default()),
            rate_limiter: Arc::new(HostRateLimiter::new(1.5)),
            link_ttl: RwLock::new(Duration::from_secs(600)),
        }
    }

    pub async fn reload_from_config(
        &self,
        cfg: &Pan115Config,
        on_open_refreshed: Option<TokenRefreshedCallback>,
    ) {
        self.rate_limiter.set_qps(cfg.qps);
        let next_cookie = (!cfg.cookie.cookie.trim().is_empty()).then(|| {
            Arc::new(
                CookieDriver::new(self.client.clone(), cfg.cookie.cookie.trim().to_string())
                    .with_rate_limiter(self.rate_limiter.clone()),
            )
        });
        let has_open = !cfg.open_api.access_token.trim().is_empty()
            || !cfg.open_api.refresh_token.trim().is_empty();
        let next_open = has_open.then(|| {
            Arc::new(
                OpenApiDriver::new(
                    self.client.clone(),
                    cfg.open_api.app_id.clone(),
                    OpenTokenState {
                        access_token: cfg.open_api.access_token.clone(),
                        refresh_token: cfg.open_api.refresh_token.clone(),
                        expires_at: cfg.open_api.token_expires_at,
                    },
                    on_open_refreshed,
                )
                .with_rate_limiter(self.rate_limiter.clone()),
            )
        });
        *self.cookie.write().await = next_cookie;
        *self.open_api.write().await = next_open;
        *self.link_ttl.write().await = Duration::from_secs(cfg.strm.link_cache_ttl_secs.max(30));
        self.link_cache.clear().await;
    }

    pub async fn set_drivers_for_test(
        &self,
        cookie: Option<Arc<CookieDriver>>,
        open_api: Option<Arc<OpenApiDriver>>,
    ) {
        *self.cookie.write().await = cookie;
        *self.open_api.write().await = open_api;
        self.link_cache.clear().await;
    }

    pub async fn capabilities(&self) -> CapabilitySummary {
        let has_cookie = self.cookie.read().await.is_some();
        let has_open_api = self.open_api.read().await.is_some();
        let any = has_cookie || has_open_api;
        CapabilitySummary {
            has_cookie,
            has_open_api,
            can_upload: any,
            can_download: any,
            can_browse: any,
            can_checkin: has_cookie,
            can_life_events: has_cookie,
            can_share: has_cookie,
            can_offline: has_cookie,
            checkin_note: if has_cookie {
                "就绪（需移动端/Android/TV Cookie）".into()
            } else {
                "仅 Cookie 通道支持每日积分签到，请补充移动端 Cookie".into()
            },
            life_events_note: if has_cookie {
                "就绪".into()
            } else {
                "仅 Cookie 通道支持生活事件同步，请补充 Cookie".into()
            },
        }
    }

    pub async fn open_api_driver(&self) -> Option<Arc<OpenApiDriver>> {
        self.open_api.read().await.clone()
    }

    pub async fn cookie_driver(&self) -> Option<Arc<CookieDriver>> {
        self.cookie.read().await.clone()
    }

    /// Resolve a cloud file or folder path to a `CloudEntry` (Cookie first, Open API fallback).
    pub async fn resolve_path_to_entry(&self, cloud_path: &str) -> Result<CloudEntry, DriverError> {
        let norm = format!("/{}", cloud_path.trim().trim_matches('/'));
        let c = self.cookie.read().await.clone();
        let obj = if let Some(drv) = c {
            match drv.resolve_path_to_object(&norm).await {
                Ok(o) => o,
                Err(err) => {
                    let o = self.open_api.read().await.clone();
                    match o {
                        Some(odrv) => odrv.resolve_path_to_object(&norm).await?,
                        None => return Err(err),
                    }
                }
            }
        } else {
            let o = self.open_api.read().await.clone();
            match o {
                Some(odrv) => odrv.resolve_path_to_object(&norm).await?,
                None => return Err(DriverError::NotConfigured("no 115 credentials")),
            }
        };
        Ok(CloudEntry {
            file_id: obj.id,
            parent_id: obj.parent_id,
            name: obj.name,
            path: norm,
            is_dir: obj.is_dir,
            size: obj.size,
            sha1: obj.sha1,
            pick_code: obj.pick_code,
            updated_at: obj.updated_at,
        })
    }

    pub async fn list(&self, parent_id: &str) -> Result<Vec<CloudObject>, DriverError> {
        let c = self.cookie.read().await.clone();
        if let Some(drv) = c {
            return drv.list(parent_id).await;
        }
        let o = self.open_api.read().await.clone();
        if let Some(drv) = o {
            return drv.list(parent_id).await;
        }
        Err(DriverError::NotConfigured(
            "no 115 cookie or open_api credentials",
        ))
    }

    pub async fn mkdirs(&self, cloud_path: &str) -> Result<String, DriverError> {
        self.mkdirs_under("0", cloud_path).await
    }

    pub async fn mkdirs_under(
        &self,
        start_cid: &str,
        rel_path: &str,
    ) -> Result<String, DriverError> {
        let o = self.open_api.read().await.clone();
        if let Some(drv) = o {
            return drv.mkdirs_under(start_cid, rel_path).await;
        }
        let c = self.cookie.read().await.clone();
        if let Some(drv) = c {
            return drv.mkdirs_under(start_cid, rel_path).await;
        }
        Err(DriverError::NotConfigured("no 115 credentials"))
    }

    pub async fn rename(&self, file_id: &str, new_name: &str) -> Result<(), DriverError> {
        let c = self.cookie.read().await.clone();
        if let Some(drv) = c {
            return drv.rename(file_id, new_name).await;
        }
        let o = self.open_api.read().await.clone();
        if let Some(drv) = o {
            return drv.rename(file_id, new_name).await;
        }
        Err(DriverError::NotConfigured("no 115 credentials"))
    }

    pub async fn move_files(&self, to_cid: &str, file_ids: &[String]) -> Result<(), DriverError> {
        let c = self.cookie.read().await.clone();
        if let Some(drv) = c {
            return drv.move_files(to_cid, file_ids).await;
        }
        let o = self.open_api.read().await.clone();
        if let Some(drv) = o {
            return drv.move_files(to_cid, file_ids).await;
        }
        Err(DriverError::NotConfigured("no 115 credentials"))
    }

    pub async fn copy_files(&self, to_cid: &str, file_ids: &[String]) -> Result<(), DriverError> {
        let c = self.cookie.read().await.clone();
        if let Some(drv) = c {
            return drv.copy_files(to_cid, file_ids).await;
        }
        let o = self.open_api.read().await.clone();
        if let Some(drv) = o {
            return drv.copy_files(to_cid, file_ids).await;
        }
        Err(DriverError::NotConfigured("no 115 credentials"))
    }

    pub async fn delete(&self, file_ids: &[String]) -> Result<(), DriverError> {
        let c = self.cookie.read().await.clone();
        if let Some(drv) = c {
            return drv.delete(file_ids).await;
        }
        let o = self.open_api.read().await.clone();
        if let Some(drv) = o {
            return drv.delete(file_ids).await;
        }
        Err(DriverError::NotConfigured("no 115 credentials"))
    }

    pub async fn space_info(&self) -> Result<SpaceInfo, DriverError> {
        let o = self.open_api.read().await.clone();
        if let Some(drv) = o {
            return drv.space_info().await;
        }
        let c = self.cookie.read().await.clone();
        if let Some(drv) = c {
            return drv.space_info().await;
        }
        Err(DriverError::NotConfigured("no 115 credentials"))
    }

    pub(crate) async fn put_file(
        &self,
        parent_id: &str,
        file_path: &Path,
        file_name: &str,
        digest: crate::driver::UploadDigest,
        on_progress: &(dyn Fn(f64) + Send + Sync),
    ) -> Result<UploadOutcome, DriverError> {
        let o = self.open_api.read().await.clone();
        if let Some(drv) = o {
            return drv
                .put_file(parent_id, file_path, file_name, digest, on_progress)
                .await;
        }
        let c = self.cookie.read().await.clone();
        if let Some(drv) = c {
            return drv
                .put_file(parent_id, file_path, file_name, digest, on_progress)
                .await;
        }
        Err(DriverError::NotConfigured("no 115 credentials"))
    }

    pub async fn resolve_download_link(
        &self,
        pick_code: &str,
        client_ua: &str,
    ) -> Result<DownloadLink, DriverError> {
        if let Some(cached) = self.link_cache.get(pick_code, client_ua).await {
            return Ok(cached);
        }
        let o = self.open_api.read().await.clone();
        let link = if let Some(drv) = o {
            drv.download_url_with_ua(pick_code, client_ua).await?
        } else {
            let c = self.cookie.read().await.clone();
            match c {
                Some(drv) => drv.download_url_with_ua(pick_code, client_ua).await?,
                None => return Err(DriverError::NotConfigured("no 115 credentials")),
            }
        };
        let ttl = *self.link_ttl.read().await;
        self.link_cache
            .put(pick_code, client_ua, link.clone(), ttl)
            .await;
        Ok(link)
    }

    /// Download a small file (e.g. subtitle companion) atomically using a matching browser UA.
    pub async fn download_to_file(
        &self,
        pick_code: &str,
        dest_path: &Path,
    ) -> Result<u64, DriverError> {
        let ua = appver::browser_user_agent();
        let link = self.resolve_download_link(pick_code, &ua).await?;
        if let Some(parent) = dest_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let resp = self
            .client
            .get(&link.url)
            .header(reqwest::header::USER_AGENT, ua)
            .send()
            .await?
            .error_for_status()?;
        let tmp_path = dest_path.with_extension(format!("part.{}", uuid::Uuid::new_v4()));
        let mut file = tokio::fs::File::create(&tmp_path).await?;
        let mut stream = resp.bytes_stream();
        let mut written = 0u64;
        let write_res: Result<(), DriverError> = async {
            while let Some(chunk) = stream.next().await {
                let bytes = chunk?;
                file.write_all(&bytes).await?;
                written += bytes.len() as u64;
            }
            file.flush().await?;
            Ok(())
        }
        .await;
        drop(file);
        if let Err(err) = write_res {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(err);
        }
        if let Err(err) = tokio::fs::rename(&tmp_path, dest_path).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(err.into());
        }
        Ok(written)
    }

    pub async fn run_checkin(&self) -> Result<CheckInOutcome, DriverError> {
        let c = self.cookie.read().await.clone();
        match c {
            Some(drv) => drv.run_checkin().await,
            None => Err(DriverError::NotConfigured(
                "每日签到仅支持 Cookie 通道，请先配置移动端 Cookie",
            )),
        }
    }

    pub async fn enable_life_events(&self, app: &str) -> Result<(), DriverError> {
        let c = self.cookie.read().await.clone();
        match c {
            Some(drv) => drv.enable_life_events(app).await,
            None => Err(DriverError::NotConfigured(
                "生活事件仅支持 Cookie 通道，请先配置 Cookie",
            )),
        }
    }

    pub async fn fetch_life_event_page(
        &self,
        app: &str,
        limit: usize,
        offset: usize,
    ) -> Result<LifeEventPage, DriverError> {
        let c = self.cookie.read().await.clone();
        match c {
            Some(drv) => drv.fetch_life_event_page(app, limit, offset).await,
            None => Err(DriverError::NotConfigured(
                "生活事件仅支持 Cookie 通道，请先配置 Cookie",
            )),
        }
    }

    pub async fn list_share(
        &self,
        share_url: &str,
        parent_cid: &str,
    ) -> Result<Vec<ShareFile>, DriverError> {
        let c = self.cookie.read().await.clone();
        match c {
            Some(drv) => drv.list_share(share_url, parent_cid).await,
            None => Err(DriverError::NotConfigured(
                "分享解析仅支持 Cookie 通道，请先配置 Cookie",
            )),
        }
    }

    pub async fn save_share(
        &self,
        target_cid: &str,
        share_url: &str,
        file_ids: &[String],
    ) -> Result<usize, DriverError> {
        let c = self.cookie.read().await.clone();
        match c {
            Some(drv) => drv.save_share(target_cid, share_url, file_ids).await,
            None => Err(DriverError::NotConfigured(
                "分享转存仅支持 Cookie 通道，请先配置 Cookie",
            )),
        }
    }

    pub async fn add_offline_urls(
        &self,
        target_cid: &str,
        urls: &[String],
    ) -> Result<Vec<OfflineTaskResult>, DriverError> {
        let c = self.cookie.read().await.clone();
        match c {
            Some(drv) => drv.add_offline_urls(target_cid, urls).await,
            None => Err(DriverError::NotConfigured(
                "离线下载仅支持 Cookie 通道，请先配置 Cookie",
            )),
        }
    }

    /// Resolve a folder's full ancestor chain into `CloudEntry` directories (Open API first, Cookie fallback).
    pub async fn resolve_folder_ancestors(
        &self,
        folder_id: &str,
    ) -> Result<Vec<CloudEntry>, DriverError> {
        let fid = folder_id.trim();
        if fid.is_empty() || fid == "0" {
            return Ok(Vec::new());
        }
        let open = self.open_api.read().await.clone();
        let raw_chain = if let Some(drv) = open {
            match drv.get_folder_ancestors(fid).await {
                Ok(chain) if !chain.is_empty() => chain,
                Ok(_) | Err(_) => {
                    let c = self.cookie.read().await.clone();
                    match c {
                        Some(cdrv) => cdrv.get_folder_ancestors(fid).await?,
                        None => return Ok(Vec::new()),
                    }
                }
            }
        } else {
            let c = self.cookie.read().await.clone();
            match c {
                Some(cdrv) => cdrv.get_folder_ancestors(fid).await?,
                None => return Err(DriverError::NotConfigured("no 115 credentials")),
            }
        };
        let now_secs = chrono::Utc::now().timestamp();
        let mut cur_path = String::new();
        let mut entries = Vec::with_capacity(raw_chain.len());
        for (id, parent_id, name) in raw_chain {
            cur_path.push('/');
            cur_path.push_str(name.trim_matches('/'));
            entries.push(CloudEntry {
                file_id: id,
                parent_id,
                name,
                path: cur_path.clone(),
                is_dir: true,
                size: 0,
                sha1: String::new(),
                pick_code: String::new(),
                updated_at: now_secs,
            });
        }
        Ok(entries)
    }
}
