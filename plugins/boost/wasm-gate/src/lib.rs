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
    use alloc::{string::ToString, vec::Vec};

    use crate::logic::{
        GateVerdict, evaluate_budget_gate, matches_configured_downloader, parse_gate_config,
    };

    #[allow(dead_code)]
    mod wit_bindings {
        wit_bindgen::generate!({
            path: "wit",
            world: "crawler:plugin/hook-plugin@1.0.0",
            generate_all,
        });
    }

    use wit_bindings::crawler::plugin::{
        boost, config, log,
        types::{ApiError, ErrorCode, Event, FilterInput, GateDecision, GateInput, GatePayload, Patch},
    };
    use wit_bindings::exports::crawler::plugin::{
        hooks::Guest as HooksGuest,
        lifecycle::{Guest as LifecycleGuest, HealthState},
    };

    struct BoostGatePlugin;

    impl LifecycleGuest for BoostGatePlugin {
        fn validate(_config_schema: alloc::string::String, _state_schema: u32) -> Result<(), ApiError> {
            Ok(())
        }

        fn health() -> Result<HealthState, ApiError> {
            Ok(HealthState::Healthy)
        }
    }

    impl HooksGuest for BoostGatePlugin {
        fn filter(_input: FilterInput) -> Result<Vec<Patch>, ApiError> {
            Ok(Vec::new())
        }

        fn gate(input: GateInput) -> Result<GateDecision, ApiError> {
            if input.hook_id != "download.before" {
                return Ok(GateDecision::Abstain);
            }
            let GatePayload::DownloadBefore(db) = input.payload else {
                return Ok(GateDecision::Abstain);
            };

            let config_json = match config::get() {
                Ok(view) => view.validated_json,
                Err(_) => return Ok(GateDecision::Abstain),
            };
            let gate_cfg = match parse_gate_config(&config_json) {
                Ok(cfg) => cfg,
                Err(err) => {
                    let _ = log::write(
                        log::Level::Warn,
                        "boost gate config parse skipped",
                        &[("error".to_string(), err)],
                    );
                    return Ok(GateDecision::Abstain);
                }
            };
            if !gate_cfg.enforce_budget_on_all || gate_cfg.budget_bytes.is_none() {
                return Ok(GateDecision::Abstain);
            }

            let downloader_id = db.plan.downloader_id.trim().to_string();
            if !matches_configured_downloader(&gate_cfg, &downloader_id) {
                return Ok(GateDecision::Abstain);
            }
            let downloaders = if downloader_id.is_empty() {
                Vec::new()
            } else {
                alloc::vec![downloader_id.clone()]
            };

            let snap = match boost::snapshot(&[], &downloaders) {
                Ok(snap) => snap,
                Err(err) if err.code == ErrorCode::PermissionDenied => {
                    let _ = log::write(
                        log::Level::Warn,
                        "boost gate snapshot permission denied; abstaining",
                        &[
                            ("downloader_id".to_string(), downloader_id),
                            ("message".to_string(), err.message),
                        ],
                    );
                    return Ok(GateDecision::Abstain);
                }
                Err(err) => return Err(err),
            };
            match evaluate_budget_gate(
                &gate_cfg,
                snap.used_bytes,
                snap.reserved_bytes,
                snap.retained_file_bytes,
                &downloader_id,
            ) {
                GateVerdict::Abstain => Ok(GateDecision::Abstain),
                GateVerdict::Reject(reason) => {
                    let _ = log::write(
                        log::Level::Info,
                        "boost gate rejected download",
                        &[
                            ("downloader_id".to_string(), downloader_id),
                            ("reason".to_string(), reason.clone()),
                        ],
                    );
                    Ok(GateDecision::Reject(reason))
                }
            }
        }

        fn notify(_event: Event) -> Result<(), ApiError> {
            Ok(())
        }
    }

    use wit_bindings::export;
    export!(BoostGatePlugin with_types_in wit_bindings);
}
