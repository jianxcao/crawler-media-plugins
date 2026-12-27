//! Executable entry point for `cm.pan115` managed process plugin.

use std::sync::atomic::Ordering;

use cm_pan115::http::build_router;
use cm_pan115::log_buffer::{DEFAULT_LOG_CAPACITY, LogBuffer, LogLevelControl};
use cm_pan115::workers::AppState;
use cm_pan115::workers::checkin::spawn_checkin_scheduler;
use cm_pan115::workers::life_events::spawn_life_events_poller;
use cm_pan115::workers::strm_scheduler::spawn_strm_scheduler;
use crawler_process_plugin_sdk::PluginRuntimeEnv;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let log_buffer = LogBuffer::new(DEFAULT_LOG_CAPACITY);
    let initial_filter = std::env::var("RUST_LOG")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "info".into());
    let env_filter = EnvFilter::try_new(&initial_filter).unwrap_or_else(|_| EnvFilter::new("info"));
    let (filter_layer, reload_handle) = tracing_subscriber::reload::Layer::new(env_filter);
    let log_level = LogLevelControl::with_reload(&initial_filter, move |lvl| {
        let next = EnvFilter::try_new(lvl).map_err(|e| format!("无效的日志级别 {lvl}: {e}"))?;
        reload_handle
            .reload(next)
            .map_err(|e| format!("重载日志级别失败: {e}"))
    });
    tracing_subscriber::registry()
        .with(filter_layer)
        .with(
            tracing_subscriber::fmt::layer()
                .with_target(false)
                .with_ansi(false),
        )
        .with(log_buffer.layer())
        .init();

    let env = PluginRuntimeEnv::from_env_and_args()?;
    tracing::info!(
        plugin_id = %env.plugin_id,
        version = %env.version,
        generation = env.generation,
        data_dir = %env.data_dir.display(),
        listen = ?env.listen,
        "启动 cm.pan115 独立进程插件"
    );

    let state = AppState::init_with_logging(env.clone(), log_buffer, log_level).await?;
    cm_pan115::workers::upload::spawn_upload_recovery(state.clone())?;
    spawn_checkin_scheduler(state.clone());
    spawn_life_events_poller(state.clone());
    spawn_strm_scheduler(state.clone());

    let router = build_router(state.clone());
    let res = crawler_process_plugin_sdk::serve(&env.listen, router).await;
    state.draining.store(true, Ordering::Relaxed);
    res?;
    Ok(())
}
