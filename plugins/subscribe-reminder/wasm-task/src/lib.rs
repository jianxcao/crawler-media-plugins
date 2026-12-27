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
        format,
        string::{String, ToString},
        vec::Vec,
    };

    use crate::kv_update::{Host, read};
    use crate::logic::{
        KV_REMINDER_STATE, KV_SCHEDULE_CACHE, ReminderState, ScheduleCache, TaskPayload,
        build_movie_notification_batches, build_tv_notification_batches, local_date_and_hour,
        parse_config, should_refresh_and_notify,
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
        clock, commands, config, log,
        types::{ApiError, Command, CommandRequest, ErrorCode, Message, TaskInput, TaskOutcome},
    };
    use wit_bindings::exports::crawler::plugin::{
        lifecycle::{Guest as LifecycleGuest, HealthState},
        tasks::Guest as TasksGuest,
    };

    struct SubscribeReminderTask;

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
            let payload: TaskPayload =
                serde_json::from_str(&input.validated_input).unwrap_or_default();
            let now_ms = clock::now();
            let (today, local_hour) = local_date_and_hour(now_ms, cfg.timezone_offset_minutes);

            let cached = read::<ScheduleCache, _>(&Host, KV_SCHEDULE_CACHE)?;
            let reminder = read::<ReminderState, _>(&Host, KV_REMINDER_STATE)?;
            let (do_refresh, do_notify) = should_refresh_and_notify(
                &cfg,
                &payload,
                &today,
                local_hour,
                now_ms,
                cached.as_ref(),
                reminder.as_ref(),
            );
            if !do_refresh && !do_notify {
                return Ok(TaskOutcome {
                    partial: false,
                    progress: 100,
                    operation_ids: Vec::new(),
                    summary: "idle".to_string(),
                });
            }

            let cache = crate::collect::schedule(&cfg, &today, now_ms)?;
            let error_count = cache.error_count;
            let cache = updates::save_cache(&Host, &cache)?;
            let mut op_ids = Vec::new();
            let mut notification = None;
            if do_notify && cache.today == today {
                let tv_batches = build_tv_notification_batches(&cache.today_tv);
                let movie_batches = build_movie_notification_batches(&cache.today_movie);
                let total_batches = tv_batches.len() + movie_batches.len();
                let tag = if payload.force {
                    format!("force-{}", input.job_id)
                } else {
                    "daily".to_string()
                };
                submit_batches(&today, "tv", tv_batches, &tag, &mut op_ids);
                submit_batches(&today, "movie", movie_batches, &tag, &mut op_ids);
                // Only mark today notified when either there was nothing to send (non-force)
                // or at least one notification batch submitted successfully.
                if (total_batches == 0 && !payload.force) || !op_ids.is_empty() {
                    notification = Some((
                        today.as_str(),
                        cache.today_tv.len() + cache.today_movie.len(),
                    ));
                }
            }
            updates::save_reminder(&Host, now_ms, error_count, notification)?;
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
