#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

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
        vec::Vec,
    };

    use crate::logic::{
        EpRow, KV_REMINDER_STATE, KV_SCHEDULE_CACHE, ReminderState, ScheduleCache, SubRow,
        TaskPayload, build_movie_notification_batches, build_tv_notification_batches,
        collect_schedule, local_date_and_hour, parse_config, should_refresh_and_notify,
    };

    #[allow(dead_code)]
    mod wit_bindings {
        wit_bindgen::generate!({
            path: "wit",
            world: "crawler:plugin/task-plugin@1.0.0",
            generate_all,
        });
    }

    use wit_bindings::crawler::plugin::{
        catalog, clock, commands, config, kv, log, subscribe,
        types::{ApiError, Command, CommandRequest, ErrorCode, Message, PageRequest, TaskInput, TaskOutcome},
    };
    use wit_bindings::exports::crawler::plugin::{
        lifecycle::{Guest as LifecycleGuest, HealthState},
        tasks::Guest as TasksGuest,
    };

    struct SubscribeReminderTask;

    fn kv_get_json<T: serde::de::DeserializeOwned>(key: &str) -> Option<(T, String)> {
        let entry = kv::get(key).ok().flatten()?;
        let val = serde_json::from_slice(&entry.value).ok()?;
        Some((val, entry.etag))
    }

    fn kv_put_json<T: serde::Serialize>(key: &str, value: &T, if_match: Option<&str>) {
        if let Ok(bytes) = serde_json::to_vec(value) {
            if let Err(err) = kv::put(key, &bytes, if_match) {
                let _ = log::write(
                    log::Level::Warn,
                    "subscribe-reminder kv put failed",
                    &[("key".to_string(), key.to_string()), ("error".to_string(), err.message)],
                );
            }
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

    fn submit_batches(
        today: &str,
        kind: &str,
        batches: Vec<(String, String)>,
        op_tag: &str,
        op_ids: &mut Vec<String>,
    ) {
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
                idempotency_key: format!("sr:{today}:{kind}:{idx}:{op_tag}"),
                expected_revision: None,
            };
            match commands::submit(&req) {
                Ok(accepted) => op_ids.push(accepted.operation_id),
                Err(err) => {
                    let _ = log::write(
                        log::Level::Warn,
                        "subscribe-reminder notify submit failed",
                        &[
                            ("kind".to_string(), kind.to_string()),
                            ("error".to_string(), err.message),
                        ],
                    );
                }
            }
        }
    }

    impl LifecycleGuest for SubscribeReminderTask {
        fn validate(_config_schema: String, _state_schema: u32) -> Result<(), ApiError> {
            Ok(())
        }
        fn health() -> Result<HealthState, ApiError> {
            Ok(HealthState::Healthy)
        }
    }

    impl TasksGuest for SubscribeReminderTask {
        fn run(input: TaskInput) -> Result<TaskOutcome, ApiError> {
            if input.task_id != "check-updates" {
                return Err(ApiError {
                    code: ErrorCode::InvalidArgument,
                    message: format!("unknown task `{}`", input.task_id),
                    detail: None,
                    retry_after_ms: None,
                    operation_id: None,
                });
            }
            let cfg_raw = config::get()
                .map(|v| v.validated_json)
                .unwrap_or_else(|_| "{}".to_string());
            let cfg = parse_config(&cfg_raw);
            let payload: TaskPayload = serde_json::from_str(&input.validated_input).unwrap_or_default();
            let now_ms = clock::now();
            let (today, local_hour) = local_date_and_hour(now_ms, cfg.timezone_offset_minutes);

            let cache_pair: Option<(ScheduleCache, String)> = kv_get_json(KV_SCHEDULE_CACHE);
            let state_pair: Option<(ReminderState, String)> = kv_get_json(KV_REMINDER_STATE);
            let (do_refresh, do_notify) = should_refresh_and_notify(
                &cfg,
                &payload,
                &today,
                local_hour,
                now_ms,
                cache_pair.as_ref().map(|(c, _)| c),
                state_pair.as_ref().map(|(s, _)| s),
            );
            if !do_refresh && !do_notify {
                return Ok(TaskOutcome {
                    partial: false,
                    progress: 100,
                    operation_ids: Vec::new(),
                    summary: "idle".to_string(),
                });
            }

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
                                Err(err) => {
                                    error_count += 1;
                                    let _ = log::write(
                                        log::Level::Warn,
                                        "catalog season_episodes failed",
                                        &[("tmdb_id".to_string(), tmdb_id.to_string()), ("error".to_string(), err.message)],
                                    );
                                }
                            }
                        }
                    }
                } else if sub.kind == "movie" && cfg.subtypes.iter().any(|s| s == "movie") {
                    if !releases_map.contains_key(tmdb_id) {
                        match catalog::movie_release(tmdb_id) {
                            Ok(rel) => {
                                releases_map.insert(tmdb_id.to_string(), rel);
                            }
                            Err(err) => {
                                error_count += 1;
                                let _ = log::write(
                                    log::Level::Warn,
                                    "catalog movie_release failed",
                                    &[("tmdb_id".to_string(), tmdb_id.to_string()), ("error".to_string(), err.message)],
                                );
                            }
                        }
                    }
                }
            }

            let cache = collect_schedule(&today, now_ms, &cfg, &subs, &episodes_map, &releases_map, error_count);
            kv_put_json(KV_SCHEDULE_CACHE, &cache, cache_pair.as_ref().map(|(_, e)| e.as_str()));

            let mut op_ids = Vec::new();
            let mut last_notified_date = state_pair.as_ref().and_then(|(s, _)| s.last_notified_date.clone());
            let mut last_notify_count = state_pair.as_ref().map_or(0, |(s, _)| s.last_notify_count);
            if do_notify {
                let tv_batches = build_tv_notification_batches(&cache.today_tv);
                let movie_batches = build_movie_notification_batches(&cache.today_movie);
                let total_batches = tv_batches.len() + movie_batches.len();
                let tag = if payload.force { format!("force-{}", input.job_id) } else { "daily".to_string() };
                submit_batches(&today, "tv", tv_batches, &tag, &mut op_ids);
                submit_batches(&today, "movie", movie_batches, &tag, &mut op_ids);
                // Only mark today notified when either there was nothing to send (non-force)
                // or at least one notification batch submitted successfully.
                if (total_batches == 0 && !payload.force) || !op_ids.is_empty() {
                    last_notified_date = Some(today.clone());
                    last_notify_count = cache.today_tv.len() + cache.today_movie.len();
                }
            }
            let new_state = ReminderState {
                last_notified_date,
                last_notify_count,
                last_run_ms: now_ms,
                last_error_count: error_count,
            };
            kv_put_json(KV_REMINDER_STATE, &new_state, state_pair.as_ref().map(|(_, e)| e.as_str()));

            let summary = serde_json::json!({
                "today": today,
                "today_tv": cache.today_tv.len(),
                "today_movie": cache.today_movie.len(),
                "upcoming": cache.upcoming.len(),
                "notified_batches": op_ids.len(),
                "errors": error_count,
            })
            .to_string();

            Ok(TaskOutcome {
                partial: error_count > 0,
                progress: 100,
                operation_ids: op_ids,
                summary,
            })
        }
    }

    use wit_bindings::export;
    export!(SubscribeReminderTask with_types_in wit_bindings);
}
