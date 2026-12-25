#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

#[path = "../../wasm-task/src/logic.rs"]
pub mod logic;

#[cfg(target_arch = "wasm32")]
#[global_allocator]
static ALLOC: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

#[cfg(all(target_arch = "wasm32", not(test)))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    core::arch::wasm32::unreachable()
}

/// Minimal C ABI `memcmp` symbol for `no_std` wasm32 codegen.
///
/// # Safety
/// Callers must pass valid non-null pointers `s1` and `s2` readable for `n` bytes.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcmp(
    s1: *const core::ffi::c_void,
    s2: *const core::ffi::c_void,
    n: usize,
) -> i32 {
    let p1 = s1.cast::<u8>();
    let p2 = s2.cast::<u8>();
    let mut i = 0;
    while i < n {
        // SAFETY: `i < n`, within caller-guaranteed valid readable `n`-byte buffers.
        let a = unsafe { *p1.add(i) };
        let b = unsafe { *p2.add(i) };
        if a != b {
            return i32::from(a) - i32::from(b);
        }
        i += 1;
    }
    0
}

/// Canonical ABI `cabi_realloc` exported for WIT host-to-guest allocations.
///
/// # Safety
/// Callers must pass a power-of-two `align` and, when `old_len > 0` and `old_ptr` is non-null,
/// a pointer previously allocated by this allocator with `(old_len, align)`.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cabi_realloc(
    old_ptr: *mut u8,
    old_len: usize,
    align: usize,
    new_len: usize,
) -> *mut u8 {
    use core::alloc::Layout;
    let align = align.max(1);
    if new_len == 0 {
        return align as *mut u8;
    }
    // SAFETY: Caller upholds Canonical ABI alignment/size invariants and valid prior `old_ptr`.
    let ptr = unsafe {
        if old_len == 0 || old_ptr.is_null() {
            let Ok(layout) = Layout::from_size_align(new_len, align) else {
                core::arch::wasm32::unreachable();
            };
            alloc::alloc::alloc(layout)
        } else {
            let Ok(old_layout) = Layout::from_size_align(old_len, align) else {
                core::arch::wasm32::unreachable();
            };
            alloc::alloc::realloc(old_ptr, old_layout, new_len)
        }
    };
    if ptr.is_null() {
        core::arch::wasm32::unreachable();
    }
    ptr
}

#[cfg(target_arch = "wasm32")]
mod guest {
    use alloc::{
        collections::BTreeMap,
        format,
        string::{String, ToString},
        vec,
        vec::Vec,
    };
    use serde::Deserialize;

    use crate::logic::{
        KV_DATES_INDEX, KV_LAST_NOTIFY, LastNotifyState, NotifyResult, SiteDailySnapshot,
        build_summary, date_from_epoch_ms, parse_config, prune_dates, resolve_manual_notification,
        sha256_hex, snap_key,
    };

    #[allow(dead_code)]
    mod wit_bindings {
        wit_bindgen::generate!({
            path: "wit",
            world: "crawler:plugin/endpoint-plugin@1.0.0",
            generate_all,
        });
    }

    use wit_bindings::crawler::plugin::{
        clock, commands, config, kv, site,
        types::{
            ApiError, Command, CommandRequest, EndpointRequest, EndpointResponse, ErrorCode,
            Header, Message, PageRequest,
        },
    };
    use wit_bindings::exports::crawler::plugin::{
        endpoints::Guest as EndpointsGuest,
        lifecycle::{Guest as LifecycleGuest, HealthState},
    };

    struct SiteStatisticApi;

    #[derive(Default, Deserialize)]
    struct RefreshPayload {
        #[serde(default)]
        site_id: Option<String>,
        #[serde(default)]
        send_notify: bool,
    }

    fn json_response<T: serde::Serialize>(status: u16, value: &T) -> EndpointResponse {
        let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
        EndpointResponse {
            status,
            headers: vec![Header {
                name: "content-type".to_string(),
                value: "application/json".to_string(),
            }],
            body,
        }
    }

    fn kv_get_json<T: serde::de::DeserializeOwned>(key: &str) -> Option<(T, String)> {
        let entry = kv::get(key).ok().flatten()?;
        let val = serde_json::from_slice(&entry.value).ok()?;
        Some((val, entry.etag))
    }

    fn kv_put_with_retry(key: &str, bytes: &[u8], if_match: Option<&str>) {
        if let Err(err) = kv::put(key, bytes, if_match)
            && matches!(err.code, ErrorCode::Conflict)
        {
            let _ = kv::put(key, bytes, None);
        }
    }

    fn list_enabled_sites() -> Result<Vec<(String, String, String)>, ApiError> {
        let mut cursor: Option<String> = None;
        let mut out = Vec::new();
        for _ in 0..50 {
            let page = site::list(&PageRequest { cursor, limit: 100 })?;
            for item in page.items {
                if item.enabled {
                    out.push((item.id, item.handle, item.name));
                }
            }
            match page.next_cursor {
                Some(next) if !next.is_empty() => cursor = Some(next),
                _ => break,
            }
        }
        Ok(out)
    }

    fn load_summary(
        today: &str,
        cfg: &crate::logic::PluginConfig,
        all_sites: &[(String, String, String)],
    ) -> crate::logic::SummaryResponse {
        let dates: Vec<String> = kv_get_json(KV_DATES_INDEX)
            .map(|(d, _)| d)
            .unwrap_or_default();
        let mut history = BTreeMap::new();
        for day in dates.iter().rev().take(14) {
            if let Some((map, _)) = kv_get_json::<BTreeMap<String, SiteDailySnapshot>>(&snap_key(day)) {
                history.insert(day.clone(), map);
            }
        }
        let active_pairs: Vec<(String, String)> = all_sites
            .iter()
            .filter(|(id, _, _)| cfg.site_ids.is_empty() || cfg.site_ids.iter().any(|s| s == id))
            .map(|(id, _, name)| (id.clone(), name.clone()))
            .collect();
        let last_notify = kv_get_json::<LastNotifyState>(KV_LAST_NOTIFY).map(|(s, _)| s);
        build_summary(today, cfg, &active_pairs, &history, last_notify)
    }

    impl LifecycleGuest for SiteStatisticApi {
        fn validate(_config_schema: String, _state_schema: u32) -> Result<(), ApiError> {
            Ok(())
        }
        fn health() -> Result<HealthState, ApiError> {
            Ok(HealthState::Healthy)
        }
    }

    impl EndpointsGuest for SiteStatisticApi {
        fn handle(request: EndpointRequest) -> Result<EndpointResponse, ApiError> {
            let cfg_raw = config::get()
                .map(|v| v.validated_json)
                .unwrap_or_else(|_| "{}".to_string());
            let cfg = parse_config(&cfg_raw);
            let now_ms = clock::now();
            let today = date_from_epoch_ms(now_ms, cfg.timezone_offset_minutes);
            let path = request.path.split('?').next().unwrap_or(&request.path);

            match (request.method.as_str(), path) {
                ("GET", "/summary") => {
                    let all_sites = list_enabled_sites()?;
                    let summary = load_summary(&today, &cfg, &all_sites);
                    Ok(json_response(200, &summary))
                }
                ("POST", "/refresh") => {
                    let payload: RefreshPayload = if request.body.is_empty() {
                        RefreshPayload::default()
                    } else {
                        serde_json::from_slice(&request.body).map_err(|_| ApiError {
                            code: ErrorCode::InvalidArgument,
                            message: "invalid JSON body".to_string(),
                            detail: None,
                            retry_after_ms: None,
                            operation_id: None,
                        })?
                    };
                    let all_sites = list_enabled_sites()?;
                    let targets: Vec<_> = all_sites
                        .iter()
                        .filter(|(id, _, _)| match payload.site_id.as_deref() {
                            Some(only) if !only.is_empty() => id == only,
                            _ => cfg.site_ids.is_empty() || cfg.site_ids.iter().any(|s| s == id),
                        })
                        .cloned()
                        .collect();
                    let (mut today_map, today_etag): (BTreeMap<String, SiteDailySnapshot>, Option<String>) =
                        kv_get_json(&snap_key(&today))
                            .map(|(m, e)| (m, Some(e)))
                            .unwrap_or_default();
                    for (sid, handle, name) in &targets {
                        match site::stats_detail(handle, true) {
                            Ok(stats) => {
                                today_map.insert(
                                    sid.clone(),
                                    SiteDailySnapshot {
                                        site_id: sid.clone(),
                                        name: name.clone(),
                                        updated_day: today.clone(),
                                        observed_at_ms: now_ms,
                                        uploaded: stats.uploaded,
                                        downloaded: stats.downloaded,
                                        ratio: stats.ratio,
                                        bonus: stats.bonus,
                                        seeding: stats.seeding,
                                        seeding_size: stats.seeding_size,
                                        username: stats.username,
                                        user_level: stats.user_level,
                                        error: None,
                                    },
                                );
                            }
                            Err(err) => {
                                today_map
                                    .entry(sid.clone())
                                    .and_modify(|s| {
                                        if s.uploaded.is_none() && s.downloaded.is_none() {
                                            s.error = Some(err.message.clone());
                                        }
                                    })
                                    .or_insert(SiteDailySnapshot {
                                        site_id: sid.clone(),
                                        name: name.clone(),
                                        updated_day: today.clone(),
                                        observed_at_ms: now_ms,
                                        error: Some(err.message),
                                        ..Default::default()
                                    });
                            }
                        }
                    }
                    if !targets.is_empty() {
                        if let Ok(bytes) = serde_json::to_vec(&today_map) {
                            kv_put_with_retry(&snap_key(&today), &bytes, today_etag.as_deref());
                        }
                        let (mut dates, dates_etag): (Vec<String>, Option<String>) =
                            kv_get_json(KV_DATES_INDEX)
                                .map(|(d, e)| (d, Some(e)))
                                .unwrap_or_default();
                        dates.push(today.clone());
                        let (kept, removed) = prune_dates(dates, cfg.retain_days);
                        for old in &removed {
                            let _ = kv::delete(&snap_key(old), None);
                        }
                        if let Ok(bytes) = serde_json::to_vec(&kept) {
                            kv_put_with_retry(KV_DATES_INDEX, &bytes, dates_etag.as_deref());
                        }
                    }
                    let mut summary = load_summary(&today, &cfg, &all_sites);
                    if payload.send_notify {
                        match resolve_manual_notification(&summary, &cfg.notify_type) {
                            Ok((mode, body, note)) => {
                                let fp = sha256_hex(body.as_bytes());
                                let req = CommandRequest {
                                    action: Command::NotifySend((
                                        Message {
                                            title: "站点数据统计".to_string(),
                                            body,
                                            level: "info".to_string(),
                                            link: Some("/plugin-apps/cm.site-statistic".to_string()),
                                        },
                                        Vec::new(),
                                    )),
                                    idempotency_key: format!("site-stat-manual:{now_ms}:{}", &fp[..12]),
                                    expected_revision: None,
                                };
                                match commands::submit(&req) {
                                    Ok(_) => {
                                        let last_etag = kv_get_json::<LastNotifyState>(KV_LAST_NOTIFY)
                                            .map(|(_, e)| e);
                                        let state = LastNotifyState {
                                            date: today,
                                            notify_type: mode.to_string(),
                                            fingerprint: fp,
                                            sent_at_ms: now_ms,
                                        };
                                        if let Ok(bytes) = serde_json::to_vec(&state) {
                                            kv_put_with_retry(
                                                KV_LAST_NOTIFY,
                                                &bytes,
                                                last_etag.as_deref(),
                                            );
                                        }
                                        summary.notify_result = Some(NotifyResult {
                                            sent: true,
                                            mode: mode.to_string(),
                                            reason: note,
                                        });
                                    }
                                    Err(err) => {
                                        summary.notify_result = Some(NotifyResult {
                                            sent: false,
                                            mode: mode.to_string(),
                                            reason: Some(format!("通知提交失败：{}", err.message)),
                                        });
                                    }
                                }
                            }
                            Err((mode, reason)) => {
                                summary.notify_result = Some(NotifyResult {
                                    sent: false,
                                    mode: mode.to_string(),
                                    reason: Some(reason),
                                });
                            }
                        }
                    }
                    Ok(json_response(200, &summary))
                }
                _ => Err(ApiError {
                    code: ErrorCode::NotFound,
                    message: format!("unknown endpoint {} {}", request.method, path),
                    detail: None,
                    retry_after_ms: None,
                    operation_id: None,
                }),
            }
        }
    }

    use wit_bindings::export;
    export!(SiteStatisticApi with_types_in wit_bindings);
}
