//! Unified 115 driver combining optional Cookie and Open API channels + UA-keyed LinkCache.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;

use super::cookie::CookieDriver;
use super::open_api::{OpenApiDriver, OpenTokenState, TokenRefreshedCallback};
use super::{CheckInOutcome, CloudObject, DownloadLink, DriverError, LifeEventPage, UploadOutcome};
use crate::config::Pan115Config;

#[derive(Clone, Debug, Serialize)]
pub struct CapabilitySummary {
    pub has_cookie: bool,
    pub has_open_api: bool,
    pub can_upload: bool,
    pub can_download: bool,
    pub can_browse: bool,
    pub can_checkin: bool,
    pub can_life_events: bool,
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
    link_ttl: RwLock<Duration>,
}

impl UnifiedDriver {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            cookie: RwLock::new(None),
            open_api: RwLock::new(None),
            link_cache: Arc::new(LinkCache::default()),
            link_ttl: RwLock::new(Duration::from_secs(600)),
        }
    }

    pub async fn reload_from_config(
        &self,
        cfg: &Pan115Config,
        on_open_refreshed: Option<TokenRefreshedCallback>,
    ) {
        let next_cookie = (!cfg.cookie.cookie.trim().is_empty())
            .then(|| Arc::new(CookieDriver::new(self.client.clone(), cfg.cookie.cookie.trim().to_string())));
        let has_open = !cfg.open_api.access_token.trim().is_empty()
            || !cfg.open_api.refresh_token.trim().is_empty();
        let next_open = has_open.then(|| {
            Arc::new(OpenApiDriver::new(
                self.client.clone(),
                cfg.open_api.app_id.clone(),
                OpenTokenState {
                    access_token: cfg.open_api.access_token.clone(),
                    refresh_token: cfg.open_api.refresh_token.clone(),
                    expires_at: cfg.open_api.token_expires_at,
                },
                on_open_refreshed,
            ))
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

    pub async fn list(&self, parent_id: &str) -> Result<Vec<CloudObject>, DriverError> {
        let c = self.cookie.read().await.clone();
        if let Some(drv) = c {
            return drv.list(parent_id).await;
        }
        let o = self.open_api.read().await.clone();
        if let Some(drv) = o {
            return drv.list(parent_id).await;
        }
        Err(DriverError::NotConfigured("no 115 cookie or open_api credentials"))
    }

    pub async fn mkdirs(&self, cloud_path: &str) -> Result<String, DriverError> {
        let o = self.open_api.read().await.clone();
        if let Some(drv) = o {
            return drv.mkdirs(cloud_path).await;
        }
        let c = self.cookie.read().await.clone();
        if let Some(drv) = c {
            return drv.mkdirs(cloud_path).await;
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

    pub async fn put_file(
        &self,
        parent_id: &str,
        file_path: &Path,
        file_name: &str,
        on_progress: &(dyn Fn(f64) + Send + Sync),
    ) -> Result<UploadOutcome, DriverError> {
        let o = self.open_api.read().await.clone();
        if let Some(drv) = o {
            return drv.put_file(parent_id, file_path, file_name, on_progress).await;
        }
        let c = self.cookie.read().await.clone();
        if let Some(drv) = c {
            return drv.put_file(parent_id, file_path, file_name, on_progress).await;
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
        self.link_cache.put(pick_code, client_ua, link.clone(), ttl).await;
        Ok(link)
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
}
