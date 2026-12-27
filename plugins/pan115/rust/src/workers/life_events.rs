//! Keep the receipt watermark independent from ordered, replayable STRM changes.

mod admin;
mod files;
mod ownership;
mod plan;
mod receive;

use std::time::Duration;

use serde::Serialize;

pub(crate) use admin::{AdminChange, spawn_admin_recovery};
use files::{Intent, SyncContext};

use super::{AppState, now_ms};
use crate::config::{Pan115Config, StrmMappingRule, cloud_path_in_dir};
use crate::store::LifeEventItem;

#[derive(Clone, Debug, Serialize)]
pub struct LifeEventsPollSummary {
    pub fetched: usize,
    pub inserted: usize,
    pub last_event_id: i64,
    pub triggered_strm_sync: bool,
}

pub async fn run_life_events_poll(state: &AppState) -> Result<LifeEventsPollSummary, String> {
    let _lease = state
        .state_db
        .start_life_poll()
        .ok_or("生活事件轮询已在运行")?;
    let _job = state.track_job();
    let cfg = state.config.read().await.clone();
    // An unavailable feed must not prevent an already-durable intent from completing.
    let receipt = receive::receive(state, &cfg.life_events.app).await;
    let triggered = apply_pending(state, &cfg).await?;
    let mut summary = receipt?;
    summary.triggered_strm_sync = triggered;
    state
        .state_db
        .prune_expired_history(now_ms())
        .map_err(|e| format!("清理生活事件历史失败: {e}"))?;
    Ok(summary)
}

async fn apply_pending(state: &AppState, cfg: &Pan115Config) -> Result<bool, String> {
    let context = SyncContext::new(state, cfg).await;
    let mut triggered = false;
    loop {
        let pending = state
            .state_db
            .pending_life_events()
            .map_err(|e| e.to_string())?;
        if pending.is_empty() {
            return Ok(triggered);
        }
        for (item, saved) in pending {
            let replay = saved.is_some();
            let intent = match saved {
                Some(json) => serde_json::from_str::<Intent>(&json)
                    .map_err(|e| format!("读取生活事件意图失败: {e}"))?,
                None => {
                    let changes = plan::plan(state, cfg, &item).await?;
                    let intent = context.prepare(changes).await?;
                    let json = serde_json::to_string(&intent).map_err(|e| e.to_string())?;
                    state
                        .state_db
                        .save_life_intent(item.event_id, &json)
                        .map_err(|e| e.to_string())?;
                    intent
                }
            };
            let id = format!("life-refresh:{}", item.event_id);
            let action = context.execute(&intent, replay, id).await?;
            let publish = state
                .state_db
                .finish_life_event(item.event_id, action.as_ref(), now_ms())
                .map_err(|e| format!("提交生活事件 {} 和刷新动作失败: {e}", item.event_id))?;
            if let Some(action) = action
                && publish
            {
                state.action_hub.publish_committed(action);
                triggered = true;
            }
        }
    }
}
fn best_life_event_rule<'a>(
    cfg: &'a Pan115Config,
    cloud_path: &str,
) -> Option<&'a StrmMappingRule> {
    cfg.strm_mappings
        .iter()
        .filter(|r| r.enabled && r.life_event_sync && cloud_path_in_dir(cloud_path, &r.cloud_dir))
        .max_by_key(|r| r.cloud_dir.trim_matches('/').len())
}

fn normalized_jump_dirs(cfg: &Pan115Config, rule: &StrmMappingRule) -> Vec<String> {
    let src = if !rule.jump_dirs.is_empty() {
        &rule.jump_dirs
    } else {
        &cfg.strm.jump_dirs
    };
    src.iter()
        .map(|s| s.trim().trim_matches('/').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn spawn_life_events_poller(state: AppState) {
    tokio::spawn(async move {
        loop {
            let cfg = state.config.read().await.clone();
            let interval = cfg.life_events.poll_interval_secs.max(30);
            tokio::time::sleep(Duration::from_secs(interval)).await;
            if !cfg.life_events.enabled {
                continue;
            }
            if !state.driver.capabilities().await.can_life_events {
                continue;
            }
            if let Err(err) = run_life_events_poll(&state).await {
                tracing::warn!(error = %err, "定时轮询生活事件失败");
            }
        }
    });
}

#[cfg(test)]
mod tests;
