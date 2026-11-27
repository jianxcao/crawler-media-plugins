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
    use alloc::{format, string::ToString, vec::Vec};

    use crate::logic::{
        ActionKind, DailyRunSummary, SiteCheckinRecord, SiteRecord, build_idempotency_key,
        encode_daily_run_summary, resolve_run_plan, select_target_sites,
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
            ApiError, Command, CommandRequest, ErrorCode, MaintenanceAction, PageRequest,
            TaskInput, TaskOutcome,
        },
    };
    use wit_bindings::exports::crawler::plugin::{
        lifecycle::{Guest as LifecycleGuest, HealthState},
        tasks::Guest as TasksGuest,
    };

    struct CheckinPlugin;

    fn invalid_arg(message: impl Into<alloc::string::String>) -> ApiError {
        ApiError {
            code: ErrorCode::InvalidArgument,
            message: message.into(),
            detail: None,
            retry_after_ms: None,
            operation_id: None,
        }
    }

    fn list_all_sites() -> Result<Vec<SiteRecord>, ApiError> {
        let mut cursor: Option<alloc::string::String> = None;
        let mut out = Vec::new();
        for _ in 0..100 {
            let page = site::list(&PageRequest { cursor, limit: 100 })?;
            for item in page.items {
                out.push(SiteRecord {
                    id: item.id,
                    handle: item.handle,
                    name: item.name,
                    enabled: item.enabled,
                });
            }
            match page.next_cursor {
                Some(next) if !next.is_empty() => cursor = Some(next),
                _ => break,
            }
        }
        Ok(out)
    }

    impl LifecycleGuest for CheckinPlugin {
        fn validate(_config_schema: alloc::string::String, _state_schema: u32) -> Result<(), ApiError> {
            Ok(())
        }

        fn health() -> Result<HealthState, ApiError> {
            Ok(HealthState::Healthy)
        }
    }

    impl TasksGuest for CheckinPlugin {
        fn run(input: TaskInput) -> Result<TaskOutcome, ApiError> {
            if input.task_id != "check-in" {
                return Err(invalid_arg(format!("unknown task `{}`", input.task_id)));
            }

            let config_json = match config::get() {
                Ok(view) => view.validated_json,
                Err(_) => "{}".to_string(),
            };

            let plan = resolve_run_plan(&config_json, &input.validated_input)
                .map_err(invalid_arg)?;
            let all_sites = list_all_sites()?;
            let (total_enabled, targets) = select_target_sites(&all_sites, &plan.filter_sites);
            let now_ms = clock::now();

            let maintenance_action = match plan.action {
                ActionKind::CheckIn => MaintenanceAction::CheckIn,
                ActionKind::VerifySession => MaintenanceAction::VerifySession,
            };

            let mut operation_ids = Vec::new();
            let mut site_records = Vec::with_capacity(targets.len());
            let mut failed_count = 0usize;

            for site_item in &targets {
                let idem_key = build_idempotency_key(
                    &input.task_id,
                    &input.job_id,
                    input.attempt,
                    &site_item.id,
                    now_ms,
                );
                let req = CommandRequest {
                    action: Command::SiteMaintenance((
                        site_item.handle.clone(),
                        maintenance_action,
                    )),
                    idempotency_key: idem_key,
                    expected_revision: None,
                };
                match commands::submit(&req) {
                    Ok(accepted) => {
                        operation_ids.push(accepted.operation_id.clone());
                        site_records.push(SiteCheckinRecord {
                            site_id: site_item.id.clone(),
                            name: site_item.name.clone(),
                            status: "submitted".to_string(),
                            operation_id: Some(accepted.operation_id),
                            error: None,
                        });
                    }
                    Err(err) => {
                        failed_count += 1;
                        let _ = log::write(
                            log::Level::Warn,
                            "checkin command submit failed",
                            &[
                                ("site_id".to_string(), site_item.id.clone()),
                                ("error".to_string(), err.message.clone()),
                            ],
                        );
                        site_records.push(SiteCheckinRecord {
                            site_id: site_item.id.clone(),
                            name: site_item.name.clone(),
                            status: "failed".to_string(),
                            operation_id: None,
                            error: Some(err.message),
                        });
                    }
                }
            }

            let summary_record = DailyRunSummary {
                task_id: input.task_id.clone(),
                action: plan.action.as_str().to_string(),
                ran_at_ms: now_ms,
                total_enabled,
                targeted: targets.len(),
                submitted: operation_ids.len(),
                failed: failed_count,
                operation_ids: operation_ids.clone(),
                sites: site_records,
            };

            let summary_json = encode_daily_run_summary(&summary_record).map_err(invalid_arg)?;

            let existing_etag = kv::get("last_daily_run")
                .ok()
                .flatten()
                .map(|entry| entry.etag);
            if let Err(err) = kv::put("last_daily_run", summary_json.as_bytes(), existing_etag.as_deref()) {
                let _ = log::write(
                    log::Level::Warn,
                    "failed to persist last_daily_run",
                    &[("error".to_string(), err.message)],
                );
            }

            let _ = log::write(
                log::Level::Info,
                "checkin task completed",
                &[
                    ("targeted".to_string(), targets.len().to_string()),
                    ("submitted".to_string(), operation_ids.len().to_string()),
                    ("failed".to_string(), failed_count.to_string()),
                ],
            );

            Ok(TaskOutcome {
                partial: failed_count > 0,
                progress: 100,
                operation_ids,
                summary: summary_json,
            })
        }
    }

    use wit_bindings::export;
    export!(CheckinPlugin with_types_in wit_bindings);
}
