#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

#[cfg(target_arch = "wasm32")]
mod collect;
#[path = "../../../../packages/wasm-kv/mod.rs"]
pub mod kv_update;
pub mod logic;
#[cfg(test)]
mod update_tests;
pub mod updates;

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

    use crate::collect::{list_enabled_sites, observe};
    use crate::kv_update::{Host, read};
    use crate::logic::{
        KV_LAST_NOTIFY, LastNotifyState, SiteDailySnapshot, TaskPayload, build_notification_body,
        build_summary, date_from_epoch_ms, parse_config, sha256_hex, snap_key,
    };
    use crate::updates;

    #[allow(dead_code)]
    pub(crate) mod wit_bindings {
        wit_bindgen::generate!({
            path: "wit",
            world: "crawler:plugin/task-plugin@1.0.0",
            generate_all,
        });
    }

    use wit_bindings::crawler::plugin::{
        clock, commands, config,
        types::{ApiError, Command, CommandRequest, ErrorCode, Message, TaskInput, TaskOutcome},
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
            let payload: TaskPayload =
                serde_json::from_str(&input.validated_input).unwrap_or_default();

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

            let today_map = observe(&targets, &today, now_ms, payload.force_refresh);
            let failed = today_map
                .values()
                .filter(|item| item.error.is_some())
                .count();
            let succeeded = today_map.len() - failed;
            let kept = updates::save_day(&Host, &today, &today_map, cfg.retain_days)?;
            let mut history = BTreeMap::new();
            for day in kept.iter().rev().take(14) {
                if let Some(map) =
                    read::<BTreeMap<String, SiteDailySnapshot>, _>(&Host, &snap_key(day))?
                {
                    history.insert(day.clone(), map);
                }
            }
            let active_pairs: Vec<(String, String)> = all_sites
                .into_iter()
                .filter(|(id, _, _)| {
                    cfg.site_ids.is_empty() || cfg.site_ids.iter().any(|s| s == id)
                })
                .map(|(id, _, name)| (id, name))
                .collect();
            let last_notify = read::<LastNotifyState, _>(&Host, KV_LAST_NOTIFY)?;
            let summary = build_summary(&today, &cfg, &active_pairs, &history, last_notify.clone());

            let mut op_ids = Vec::new();
            let should_notify = payload.send_notify.unwrap_or(!cfg.notify_type.is_empty());
            let notify_mode = if cfg.notify_type.is_empty() {
                "inc"
            } else {
                cfg.notify_type.as_str()
            };
            if should_notify && let Some(body) = build_notification_body(&summary, notify_mode) {
                let fp = sha256_hex(body.as_bytes());
                let duplicate = last_notify.as_ref().is_some_and(|s| {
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
                        updates::save_notification(&Host, &state)?;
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
