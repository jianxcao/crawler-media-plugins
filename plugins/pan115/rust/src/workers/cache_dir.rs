//! DB-first directory listing cache with singleflight coalescing and write-after-mutation cooldown.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::Notify;

use super::now_ms;
use crate::driver::{DriverError, UnifiedDriver};
use crate::store::{CatalogDb, CloudEntry, StoreError};

const EMPTY_DIR_TTL_SECS: u64 = 15;
const WRITE_COOLDOWN: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Serialize)]
pub struct CachedDirListing {
    pub items: Vec<CloudEntry>,
    pub source: &'static str,
    pub synced_at: i64,
    pub stale_ttl_secs: u64,
}

#[derive(Default)]
pub struct DirCacheManager {
    in_flight: Arc<Mutex<HashMap<String, Arc<Notify>>>>,
    cooldown_until: Mutex<HashMap<String, Instant>>,
}

struct InFlightGuard {
    in_flight: Arc<Mutex<HashMap<String, Arc<Notify>>>>,
    key: String,
    notify: Arc<Notify>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let mut map = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        map.remove(&self.key);
        drop(map);
        self.notify.notify_waiters();
    }
}

impl DirCacheManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn list_dir(
        &self,
        driver: &UnifiedDriver,
        catalog_db: &CatalogDb,
        cid: &str,
        parent_path: &str,
        force: bool,
        ttl_secs: u64,
    ) -> Result<CachedDirListing, DriverError> {
        let cid = normalize_cid(cid);
        let norm_path = normalize_dir_path(parent_path);
        let ttl = ttl_secs.max(30);

        if !force
            && !self.is_in_cooldown(cid)
            && let Some(hit) = read_fresh_from_db(catalog_db, cid, ttl)
        {
            return Ok(hit);
        }

        // Singleflight: concurrent calls on the same `cid` wait for the leader fetch to commit.
        let sf_key = cid.to_string();
        let notify = loop {
            let existing = {
                let mut map = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(n) = map.get(&sf_key) {
                    Err(n.clone().notified_owned())
                } else {
                    let n = Arc::new(Notify::new());
                    map.insert(sf_key.clone(), n.clone());
                    Ok(n)
                }
            };
            match existing {
                Ok(leader_notify) => break leader_notify,
                Err(notified) => {
                    notified.await;
                    if !force
                        && !self.is_in_cooldown(cid)
                        && let Some(hit) = read_fresh_from_db(catalog_db, cid, ttl)
                    {
                        return Ok(hit);
                    }
                    // If force=true or leader failed, retry loop to become next leader.
                }
            }
        };

        let _guard = InFlightGuard {
            in_flight: self.in_flight.clone(),
            key: sf_key,
            notify,
        };

        let listing = catalog_db.start_listing(cid);
        let objs = driver.list(cid).await?;
        let now = now_ms();
        let entries: Vec<CloudEntry> = objs
            .into_iter()
            .map(|o| {
                let path = join_cloud_path(&norm_path, &o.name);
                CloudEntry {
                    file_id: o.id,
                    parent_id: cid.to_string(),
                    name: o.name,
                    path,
                    is_dir: o.is_dir,
                    size: o.size,
                    sha1: o.sha1,
                    pick_code: o.pick_code,
                    updated_at: if o.updated_at > 0 { o.updated_at } else { now },
                }
            })
            .collect();

        catalog_db
            .replace_listing(listing, &norm_path, &entries, now)
            .map_err(|error| {
                tracing::warn!(%cid, %error, "目录快照未提交，等待重新刷新");
                DriverError::Io(std::io::Error::other("目录缓存未更新，请重新刷新"))
            })?;
        let ordered = catalog_db.list_children(cid).unwrap_or_else(|error| {
            tracing::warn!(%cid, %error, "读取新目录缓存失败，使用已提交的远端列表");
            entries
        });
        Ok(CachedDirListing {
            items: ordered,
            source: "remote",
            synced_at: now,
            stale_ttl_secs: ttl,
        })
    }

    pub fn mark_dir_dirty(&self, catalog_db: &CatalogDb, cid: &str) -> Result<(), StoreError> {
        let cid = normalize_cid(cid);
        catalog_db.invalidate_dir(cid)?;
        let mut map = self
            .cooldown_until
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        map.insert(cid.to_string(), Instant::now() + WRITE_COOLDOWN);
        Ok(())
    }

    pub fn invalidate_all(&self, catalog_db: &CatalogDb) -> Result<(), StoreError> {
        catalog_db.invalidate_all_dirs()?;
        let mut map = self
            .cooldown_until
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        map.clear();
        Ok(())
    }

    fn is_in_cooldown(&self, cid: &str) -> bool {
        let mut map = self
            .cooldown_until
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(until) = map.get(cid).copied() {
            if Instant::now() < until {
                return true;
            }
            map.remove(cid);
        }
        false
    }
}

fn read_fresh_from_db(
    catalog_db: &CatalogDb,
    cid: &str,
    ttl_secs: u64,
) -> Option<CachedDirListing> {
    let state = catalog_db.get_dir_sync_state(cid).unwrap_or_else(|error| {
        tracing::warn!(%cid, %error, "读取缓存时间失败，重新拉取目录");
        None
    })?;
    let effective_ttl = if state.item_count == 0 {
        EMPTY_DIR_TTL_SECS
    } else {
        ttl_secs
    };
    let age_ms = now_ms().saturating_sub(state.synced_at);
    if age_ms >= (effective_ttl as i64) * 1000 {
        return None;
    }
    let items = catalog_db
        .list_children(cid)
        .map_err(|error| {
            tracing::warn!(%cid, %error, "读取缓存列表失败，重新拉取目录");
        })
        .ok()?;
    Some(CachedDirListing {
        items,
        source: "cache",
        synced_at: state.synced_at,
        stale_ttl_secs: effective_ttl,
    })
}

fn normalize_cid(cid: &str) -> &str {
    let t = cid.trim();
    if t.is_empty() { "0" } else { t }
}

fn normalize_dir_path(path: &str) -> String {
    let t = path.trim();
    if t.is_empty() || t == "/" {
        "/".into()
    } else if t.starts_with('/') {
        t.trim_end_matches('/').to_string()
    } else {
        format!("/{}", t.trim_end_matches('/'))
    }
}

pub fn join_cloud_path(parent_path: &str, name: &str) -> String {
    let base = parent_path.trim_end_matches('/');
    if base.is_empty() || base == "/" {
        format!("/{name}")
    } else {
        format!("{base}/{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::cookie::{CookieDriver, CookieEndpoints};
    use axum::routing::get;
    use axum::{Json, Router};
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn spawn_mock_list_server(
        calls: Arc<AtomicUsize>,
        phase: Arc<AtomicUsize>,
    ) -> std::net::SocketAddr {
        let app = Router::new().route(
            "/files",
            get(
                move |axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>| {
                    let calls = calls.clone();
                    let phase = phase.clone();
                    async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        let cid = q.get("cid").map(String::as_str).unwrap_or("0");
                        if cid == "99" {
                            return Json(json!({ "state": true, "data": [] }));
                        }
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        let data = if phase.load(Ordering::SeqCst) == 0 {
                            json!([
                                { "fid": "f1", "n": "One.mkv", "s": 100, "pc": "pc1", "te": 10 },
                                { "fid": "f2", "n": "Two.mkv", "s": 200, "pc": "pc2", "te": 20 }
                            ])
                        } else {
                            json!([
                                { "fid": "f1", "n": "One.mkv", "s": 100, "pc": "pc1", "te": 10 }
                            ])
                        };
                        Json(json!({ "state": true, "data": data }))
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        addr
    }

    #[tokio::test]
    async fn db_first_empty_dir_singleflight_and_force_refresh_replace() {
        let tmp = tempfile::tempdir().unwrap();
        let db = CatalogDb::open(tmp.path()).unwrap();
        let cache = Arc::new(DirCacheManager::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let phase = Arc::new(AtomicUsize::new(0));
        let addr = spawn_mock_list_server(calls.clone(), phase.clone()).await;
        let base = format!("http://{addr}");

        let driver = Arc::new(UnifiedDriver::new(reqwest::Client::new()));
        let cookie = Arc::new(CookieDriver::with_endpoints(
            driver.client.clone(),
            "UID=1".into(),
            CookieEndpoints {
                webapi_base: base,
                ..CookieEndpoints::default()
            },
        ));
        driver.set_drivers_for_test(Some(cookie), None).await;

        // 1. Concurrent uncached requests coalesce into 1 remote call.
        let (r1, r2) = tokio::join!(
            cache.list_dir(&driver, &db, "0", "/", false, 300),
            cache.list_dir(&driver, &db, "0", "/", false, 300),
        );
        let r1 = r1.unwrap();
        let r2 = r2.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(r1.items.len(), 2);
        assert_eq!(r2.items.len(), 2);

        // 2. Subsequent call hits DB cache (0 additional remote calls).
        let r3 = cache
            .list_dir(&driver, &db, "0", "/", false, 300)
            .await
            .unwrap();
        assert_eq!(r3.source, "cache");
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 3. Empty directory is cached too.
        let e1 = cache
            .list_dir(&driver, &db, "99", "/Empty", false, 300)
            .await
            .unwrap();
        assert_eq!(e1.source, "remote");
        assert!(e1.items.is_empty());
        let e2 = cache
            .list_dir(&driver, &db, "99", "/Empty", false, 300)
            .await
            .unwrap();
        assert_eq!(e2.source, "cache");
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // 4. Force refresh hits remote and deletes removed item `f2` from DB.
        phase.store(1, Ordering::SeqCst);
        let r4 = cache
            .list_dir(&driver, &db, "0", "/", true, 300)
            .await
            .unwrap();
        assert_eq!(r4.source, "remote");
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert_eq!(r4.items.len(), 1);
        assert_eq!(r4.items[0].file_id, "f1");
        assert!(db.get_by_id("f2").unwrap().is_none());
    }
}
