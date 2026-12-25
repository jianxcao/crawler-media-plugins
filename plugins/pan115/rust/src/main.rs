//! Executable entry point for `cm.pan115` managed process plugin.

use std::sync::atomic::Ordering;

use cm_pan115::http::build_router;
use cm_pan115::workers::AppState;
use cm_pan115::workers::checkin::spawn_checkin_scheduler;
use cm_pan115::workers::life_events::spawn_life_events_poller;
use cm_pan115::workers::strm_scheduler::spawn_strm_scheduler;
use crawler_process_plugin_sdk::PluginRuntimeEnv;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let env = PluginRuntimeEnv::from_env_and_args()?;
    tracing::info!(
        plugin_id = %env.plugin_id,
        version = %env.version,
        generation = env.generation,
        data_dir = %env.data_dir.display(),
        listen = ?env.listen,
        "starting cm.pan115 process plugin"
    );

    let state = AppState::init(env.clone()).await?;
    spawn_checkin_scheduler(state.clone());
    spawn_life_events_poller(state.clone());
    spawn_strm_scheduler(state.clone());

    let router = build_router(state.clone());
    let res = crawler_process_plugin_sdk::serve(&env.listen, router).await;
    state.draining.store(true, Ordering::Relaxed);
    res?;
    Ok(())
}
