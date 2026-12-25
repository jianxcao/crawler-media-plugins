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
        EpRow, KV_REMINDER_STATE, KV_SCHEDULE_CACHE, NotifyResult, ReminderState, ScheduleCache,
        SubRow, build_movie_notification_batches, build_summary_response,
        build_tv_notification_batches, collect_schedule, local_date_and_hour, parse_config,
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
        catalog, clock, commands, config, kv, subscribe,
        types::{
            ApiError, Command, CommandRequest, EndpointRequest, EndpointResponse, ErrorCode,
            Header, Message, PageRequest,
        },
    };
    use wit_bindings::exports::crawler::plugin::{
        endpoints::Guest as EndpointsGuest,
        lifecycle::{Guest as LifecycleGuest, HealthState},
    };

    struct SubscribeReminderApi;

    #[derive(Default, Deserialize)]
    struct RefreshPayload {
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

    fn list_all_subscribes() -> Result<Vec<SubRow>, ApiError> {
        let mut cursor: Option<String> = None;
        let mut out = Vec::new();
        for _ in 0..50 {
            let page = subscribe::list_details(&PageRequest { cursor, limit: 100 })?;
            for item in page.items {
                out.push(SubRow {
                    id: item.id,
                    media_id: item.media_id,
                    title: item.title,
                    kind: item.kind,
                    year: item.year,
                    tmdb_id: item.tmdb_id,
                    season: item.season,
                    episode_from: item.episode_from,
                    episode_to: item.episode_to,
                    tracking_state: item.tracking_state,
                });
            }
            match page.next_cursor {
                Some(next) if !next.is_empty() => cursor = Some(next),
                _ => break,
            }
        }
        Ok(out)
    }

    impl LifecycleGuest for SubscribeReminderApi {
        fn validate(_config_schema: String, _state_schema: u32) -> Result<(), ApiError> {
            Ok(())
        }
        fn health() -> Result<HealthState, ApiError> {
            Ok(HealthState::Healthy)
        }
    }

    impl EndpointsGuest for SubscribeReminderApi {
        fn handle(request: EndpointRequest) -> Result<EndpointResponse, ApiError> {
            let cfg_raw = config::get()
                .map(|v| v.validated_json)
                .unwrap_or_else(|_| "{}".to_string());
            let cfg = parse_config(&cfg_raw);
            let now_ms = clock::now();
            let (today, _) = local_date_and_hour(now_ms, cfg.timezone_offset_minutes);
            let path = request.path.split('?').next().unwrap_or(&request.path);

            match (request.method.as_str(), path) {
                ("GET", "/summary") => {
                    let cache = kv_get_json::<ScheduleCache>(KV_SCHEDULE_CACHE).map(|(c, _)| c);
                    let state = kv_get_json::<ReminderState>(KV_REMINDER_STATE).map(|(s, _)| s);
                    let resp = build_summary_response(&today, &cfg, cache.as_ref(), state.as_ref());
                    Ok(json_response(200, &resp))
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
                    let subs = list_all_subscribes()?;
                    let mut episodes_map: BTreeMap<(String, u32), Vec<EpRow>> = BTreeMap::new();
                    let mut releases_map: BTreeMap<String, Option<String>> = BTreeMap::new();
                    let mut error_count = 0usize;
                    for sub in &subs {
                        if !cfg.include_paused && sub.tracking_state != "active" {
                            continue;
                        }
                        let Some(tmdb_id) = sub.tmdb_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                            continue;
                        };
                        if sub.kind == "tv" && cfg.subtypes.iter().any(|s| s == "tv") {
                            if let Some(season) = sub.season {
                                let key = (tmdb_id.to_string(), season);
                                if !episodes_map.contains_key(&key) {
                                    match catalog::season_episodes(tmdb_id, season) {
                                        Ok(eps) => {
                                            episodes_map.insert(
                                                key,
                                                eps.into_iter()
                                                    .map(|e| EpRow {
                                                        episode_number: e.episode_number,
                                                        air_date: e.air_date,
                                                        name: e.name,
                                                    })
                                                    .collect(),
                                            );
                                        }
                                        Err(_) => error_count += 1,
                                    }
                                }
                            }
                        } else if sub.kind == "movie" && cfg.subtypes.iter().any(|s| s == "movie") {
                            if !releases_map.contains_key(tmdb_id) {
                                match catalog::movie_release(tmdb_id) {
                                    Ok(rel) => {
                                        releases_map.insert(tmdb_id.to_string(), rel);
                                    }
                                    Err(_) => error_count += 1,
                                }
                            }
                        }
                    }

                    let cache = collect_schedule(&today, now_ms, &cfg, &subs, &episodes_map, &releases_map, error_count);
                    let cache_etag = kv_get_json::<ScheduleCache>(KV_SCHEDULE_CACHE).map(|(_, e)| e);
                    if let Ok(bytes) = serde_json::to_vec(&cache) {
                        kv_put_with_retry(KV_SCHEDULE_CACHE, &bytes, cache_etag.as_deref());
                    }

                    let state_pair: Option<(ReminderState, String)> = kv_get_json(KV_REMINDER_STATE);
                    let mut last_notified_date = state_pair.as_ref().and_then(|(s, _)| s.last_notified_date.clone());
                    let mut last_notify_count = state_pair.as_ref().map_or(0, |(s, _)| s.last_notify_count);
                    let mut notify_result = None;
                    if payload.send_notify {
                        if cache.today_tv.is_empty() && cache.today_movie.is_empty() {
                            notify_result = Some(NotifyResult {
                                sent: false,
                                batch_count: 0,
                                reason: Some("今日暂无已订阅的电视剧或电影更新，未发送通知".to_string()),
                            });
                        } else {
                            let mut sent = 0usize;
                            let mut last_err: Option<String> = None;
                            for (kind, batches) in [
                                ("tv", build_tv_notification_batches(&cache.today_tv)),
                                ("movie", build_movie_notification_batches(&cache.today_movie)),
                            ] {
                                for (idx, (title, body)) in batches.into_iter().enumerate() {
                                    let req = CommandRequest {
                                        action: Command::NotifySend((
                                            Message {
                                                title,
                                                body,
                                                level: "info".to_string(),
                                                link: Some("/plugin-apps/cm.subscribe-reminder".to_string()),
                                            },
                                            Vec::new(),
                                        )),
                                        idempotency_key: format!("sr-manual:{today}:{kind}:{idx}:{now_ms}"),
                                        expected_revision: None,
                                    };
                                    match commands::submit(&req) {
                                        Ok(_) => sent += 1,
                                        Err(err) => {
                                            if last_err.is_none() {
                                                last_err = Some(err.message);
                                            }
                                        }
                                    }
                                }
                            }
                            if sent > 0 {
                                last_notified_date = Some(today.clone());
                                last_notify_count = cache.today_tv.len() + cache.today_movie.len();
                            }
                            notify_result = Some(NotifyResult {
                                sent: sent > 0,
                                batch_count: sent,
                                reason: last_err.map(|e| format!("通知提交失败：{e}")),
                            });
                        }
                    }
                    let new_state = ReminderState {
                        last_notified_date,
                        last_notify_count,
                        last_run_ms: now_ms,
                        last_error_count: error_count,
                    };
                    if let Ok(bytes) = serde_json::to_vec(&new_state) {
                        kv_put_with_retry(KV_REMINDER_STATE, &bytes, state_pair.as_ref().map(|(_, e)| e.as_str()));
                    }
                    let mut resp = build_summary_response(&today, &cfg, Some(&cache), Some(&new_state));
                    resp.notify_result = notify_result;
                    Ok(json_response(200, &resp))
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
    export!(SubscribeReminderApi with_types_in wit_bindings);
}
