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
        KV_DATES_INDEX, KV_LAST_NOTIFY, LastNotifyState, SiteDailySnapshot, TaskPayload,
        build_notification_body, build_summary, date_from_epoch_ms, parse_config, prune_dates,
        sha256_hex, snap_key,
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
        clock, commands, config, kv, log, site,
        types::{
            ApiError, Command, CommandRequest, ErrorCode, Message, PageRequest, TaskInput,
            TaskOutcome,
        },
    };
    use wit_bindings::exports::crawler::plugin::{
        lifecycle::{Guest as LifecycleGuest, HealthState},
        tasks::Guest as TasksGuest,
    };

    struct SiteStatisticTask;

    fn invalid_arg(message: impl Into<String>) -> ApiError {
        ApiError {
            code: ErrorCode::InvalidArgument,
            message: message.into(),
            detail: None,
            retry_after_ms: None,
            operation_id: None,
        }
    }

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
                    "site-statistic kv put failed",
                    &[("key".to_string(), key.to_string()), ("error".to_string(), err.message)],
                );
            }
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

    impl LifecycleGuest for SiteStatisticTask {
        fn validate(_config_schema: String, _state_schema: u32) -> Result<(), ApiError> {
            Ok(())
        }
        fn health() -> Result<HealthState, ApiError> {
            Ok(HealthState::Healthy)
        }
    }

    impl TasksGuest for SiteStatisticTask {
        fn run(input: TaskInput) -> Result<TaskOutcome, ApiError> {
            if input.task_id != "collect" {
                return Err(invalid_arg(format!("unknown task `{}`", input.task_id)));
            }
            let cfg_raw = config::get()
                .map(|v| v.validated_json)
                .unwrap_or_else(|_| "{}".to_string());
            let cfg = parse_config(&cfg_raw);
            let payload: TaskPayload = serde_json::from_str(&input.validated_input).unwrap_or_default();

            let now_ms = clock::now();
            let today = date_from_epoch_ms(now_ms, cfg.timezone_offset_minutes);
            let all_sites = list_enabled_sites()?;

            let targets: Vec<_> = all_sites
                .iter()
                .filter(|(id, _, _)| {
                    if let Some(only) = payload.site_id.as_deref().filter(|s| !s.is_empty()) {
                        return id == only;
                    }
                    cfg.site_ids.is_empty() || cfg.site_ids.iter().any(|s| s == id)
                })
                .cloned()
                .collect();

            let (mut today_map, today_etag): (BTreeMap<String, SiteDailySnapshot>, Option<String>) =
                kv_get_json(&snap_key(&today))
                    .map(|(m, etag)| (m, Some(etag)))
                    .unwrap_or_default();

            let mut succeeded = 0usize;
            let mut failed = 0usize;
            for (site_id, handle, name) in &targets {
                match site::stats_detail(handle, payload.force_refresh) {
                    Ok(stats) => {
                        succeeded += 1;
                        today_map.insert(
                            site_id.clone(),
                            SiteDailySnapshot {
                                site_id: site_id.clone(),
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
                        failed += 1;
                        let _ = log::write(
                            log::Level::Warn,
                            "site stats_detail failed",
                            &[("site_id".to_string(), site_id.clone()), ("error".to_string(), err.message.clone())],
                        );
                        today_map
                            .entry(site_id.clone())
                            .and_modify(|s| {
                                if s.uploaded.is_none() && s.downloaded.is_none() {
                                    s.error = Some(err.message.clone());
                                }
                            })
                            .or_insert(SiteDailySnapshot {
                                site_id: site_id.clone(),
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
                kv_put_json(&snap_key(&today), &today_map, today_etag.as_deref());
            }

            let (mut dates, dates_etag): (Vec<String>, Option<String>) =
                kv_get_json(KV_DATES_INDEX)
                    .map(|(d, etag)| (d, Some(etag)))
                    .unwrap_or_default();
            if !targets.is_empty() {
                dates.push(today.clone());
            }
            let (kept, removed) = prune_dates(dates, cfg.retain_days);
            for old in &removed {
                let _ = kv::delete(&snap_key(old), None);
            }
            kv_put_json(KV_DATES_INDEX, &kept, dates_etag.as_deref());

            let mut history = BTreeMap::new();
            for day in kept.iter().rev().take(14) {
                if let Some((map, _)) = kv_get_json::<BTreeMap<String, SiteDailySnapshot>>(&snap_key(day)) {
                    history.insert(day.clone(), map);
                }
            }
            let active_pairs: Vec<(String, String)> = all_sites
                .into_iter()
                .filter(|(id, _, _)| cfg.site_ids.is_empty() || cfg.site_ids.iter().any(|s| s == id))
                .map(|(id, _, name)| (id, name))
                .collect();
            let last_notify_pair: Option<(LastNotifyState, String)> = kv_get_json(KV_LAST_NOTIFY);
            let summary = build_summary(
                &today,
                &cfg,
                &active_pairs,
                &history,
                last_notify_pair.as_ref().map(|(s, _)| s.clone()),
            );

            let mut op_ids = Vec::new();
            let should_notify = payload
                .send_notify
                .unwrap_or(!cfg.notify_type.is_empty());
            let notify_mode = if cfg.notify_type.is_empty() { "inc" } else { cfg.notify_type.as_str() };
            if should_notify {
                if let Some(body) = build_notification_body(&summary, notify_mode) {
                    let fp = sha256_hex(body.as_bytes());
                    let duplicate = last_notify_pair.as_ref().is_some_and(|(s, _)| {
                        s.date == today && s.notify_type == notify_mode && s.fingerprint == fp
                    });
                    if !duplicate {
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
                            idempotency_key: format!("site-stat:{today}:{notify_mode}:{}", &fp[..16]),
                            expected_revision: None,
                        };
                        if let Ok(accepted) = commands::submit(&req) {
                            op_ids.push(accepted.operation_id);
                            let state = LastNotifyState {
                                date: today.clone(),
                                notify_type: notify_mode.to_string(),
                                fingerprint: fp,
                                sent_at_ms: now_ms,
                            };
                            kv_put_json(
                                KV_LAST_NOTIFY,
                                &state,
                                last_notify_pair.as_ref().map(|(_, e)| e.as_str()),
                            );
                        }
                    }
                }
            }

            let out_summary = serde_json::json!({
                "today": today,
                "targeted": targets.len(),
                "succeeded": succeeded,
                "failed": failed,
                "notified": !op_ids.is_empty(),
            })
            .to_string();

            Ok(TaskOutcome {
                partial: failed > 0,
                progress: 100,
                operation_ids: op_ids,
                summary: out_summary,
            })
        }
    }

    use wit_bindings::export;
    export!(SiteStatisticTask with_types_in wit_bindings);
}
