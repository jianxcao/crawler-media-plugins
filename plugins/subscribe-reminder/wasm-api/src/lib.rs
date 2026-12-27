#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

#[cfg(target_arch = "wasm32")]
#[path = "../../wasm-task/src/collect.rs"]
mod collect;
#[path = "../../../../packages/wasm-kv/mod.rs"]
pub mod kv_update;
#[path = "../../wasm-task/src/logic.rs"]
pub mod logic;
#[cfg(test)]
#[path = "../../wasm-task/src/update_tests.rs"]
mod update_tests;
#[path = "../../wasm-task/src/updates.rs"]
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
        vec,
        vec::Vec,
    };
    use serde::Deserialize;

    use crate::kv_update::{Host, read};
    use crate::logic::{
        KV_REMINDER_STATE, KV_SCHEDULE_CACHE, NotifyResult, ReminderState, ScheduleCache,
        build_movie_notification_batches, build_summary_response, build_tv_notification_batches,
        local_date_and_hour, parse_config,
    };
    use crate::updates;

    #[allow(dead_code)]
    pub(crate) mod wit_bindings {
        wit_bindgen::generate!({
            path: "wit",
            world: "crawler:plugin/endpoint-plugin@1.0.0",
            generate_all,
        });
    }

    use wit_bindings::crawler::plugin::{
        clock, commands, config,
        types::{
            ApiError, Command, CommandRequest, EndpointRequest, EndpointResponse, ErrorCode,
            Header, Message,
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
                    let cache = read::<ScheduleCache, _>(&Host, KV_SCHEDULE_CACHE)?;
                    let state = read::<ReminderState, _>(&Host, KV_REMINDER_STATE)?;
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
                    let cache = crate::collect::schedule(&cfg, &today, now_ms)?;
                    let error_count = cache.error_count;
                    let cache = updates::save_cache(&Host, &cache)?;
                    let mut notification = None;
                    let mut notify_result = None;
                    if payload.send_notify && cache.today == today {
                        if cache.today_tv.is_empty() && cache.today_movie.is_empty() {
                            notify_result = Some(NotifyResult {
                                sent: false,
                                batch_count: 0,
                                reason: Some(
                                    "今日暂无已订阅的电视剧或电影更新，未发送通知".to_string(),
                                ),
                            });
                        } else {
                            let mut sent = 0usize;
                            let mut last_err: Option<String> = None;
                            for (kind, batches) in [
                                ("tv", build_tv_notification_batches(&cache.today_tv)),
                                (
                                    "movie",
                                    build_movie_notification_batches(&cache.today_movie),
                                ),
                            ] {
                                for (idx, (title, body)) in batches.into_iter().enumerate() {
                                    let req = CommandRequest {
                                        action: Command::NotifySend((
                                            Message {
                                                title,
                                                body,
                                                level: "info".to_string(),
                                                link: Some(
                                                    "/plugin-apps/cm.subscribe-reminder"
                                                        .to_string(),
                                                ),
                                            },
                                            Vec::new(),
                                        )),
                                        idempotency_key: format!(
                                            "sr-manual:{today}:{kind}:{idx}:{now_ms}"
                                        ),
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
                                notification = Some((
                                    today.as_str(),
                                    cache.today_tv.len() + cache.today_movie.len(),
                                ));
                            }
                            notify_result = Some(NotifyResult {
                                sent: sent > 0,
                                batch_count: sent,
                                reason: last_err.map(|e| format!("通知提交失败：{e}")),
                            });
                        }
                    }
                    let new_state =
                        updates::save_reminder(&Host, now_ms, error_count, notification)?;
                    let mut resp =
                        build_summary_response(&today, &cfg, Some(&cache), Some(&new_state));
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
