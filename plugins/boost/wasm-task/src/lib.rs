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
    use alloc::{format, string::ToString};

    use crate::logic::{extract_operation_ids, normalize_override_json};

    #[allow(dead_code)]
    mod wit_bindings {
        wit_bindgen::generate!({
            path: "wit",
            world: "crawler:plugin/task-plugin@1.0.0",
            generate_all,
        });
    }

    use wit_bindings::crawler::plugin::{
        boost, kv, log,
        types::{ApiError, ErrorCode, TaskInput, TaskOutcome},
    };
    use wit_bindings::exports::crawler::plugin::{
        lifecycle::{Guest as LifecycleGuest, HealthState},
        tasks::Guest as TasksGuest,
    };

    struct BoostTaskPlugin;

    fn invalid_arg(message: impl Into<alloc::string::String>) -> ApiError {
        ApiError {
            code: ErrorCode::InvalidArgument,
            message: message.into(),
            detail: None,
            retry_after_ms: None,
            operation_id: None,
        }
    }

    impl LifecycleGuest for BoostTaskPlugin {
        fn validate(_config_schema: alloc::string::String, _state_schema: u32) -> Result<(), ApiError> {
            Ok(())
        }

        fn health() -> Result<HealthState, ApiError> {
            Ok(HealthState::Healthy)
        }
    }

    impl TasksGuest for BoostTaskPlugin {
        fn run(input: TaskInput) -> Result<TaskOutcome, ApiError> {
            if input.task_id != "traffic-cycle" {
                return Err(invalid_arg(format!("unknown task `{}`", input.task_id)));
            }

            let override_json =
                normalize_override_json(&input.validated_input).map_err(invalid_arg)?;
            let summary = boost::run_cycle(&override_json)?;
            let operation_ids = extract_operation_ids(&summary);

            let existing_etag = kv::get("last_cycle_summary")
                .ok()
                .flatten()
                .map(|entry| entry.etag);
            let _ = kv::put("last_cycle_summary", summary.as_bytes(), existing_etag.as_deref());

            let _ = log::write(
                log::Level::Info,
                "boost traffic-cycle completed",
                &[("operation_count".to_string(), operation_ids.len().to_string())],
            );

            Ok(TaskOutcome {
                partial: false,
                progress: 100,
                operation_ids,
                summary,
            })
        }
    }

    use wit_bindings::export;
    export!(BoostTaskPlugin with_types_in wit_bindings);
}
