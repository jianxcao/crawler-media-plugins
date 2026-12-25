//! Periodic scheduler for configured `strm_mappings` rules with `schedule_enabled = true`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::AppState;
use super::bulk_strm::run_strm_mapping;

pub fn spawn_strm_scheduler(state: AppState) {
    tokio::spawn(async move {
        let mut last_run: HashMap<String, Instant> = HashMap::new();
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let cfg = state.config.read().await.clone();
            if !state.driver.capabilities().await.can_browse {
                continue;
            }
            for rule in cfg.strm_mappings {
                if !rule.enabled || !rule.schedule_enabled || rule.cloud_dir.trim().is_empty() {
                    continue;
                }
                let interval = Duration::from_secs(rule.interval_minutes.max(15) * 60);
                let due = last_run
                    .get(&rule.id)
                    .map(|t| t.elapsed() >= interval)
                    .unwrap_or(true);
                if !due {
                    continue;
                }
                last_run.insert(rule.id.clone(), Instant::now());
                let state_bg = state.clone();
                let rule_id = rule.id.clone();
                tokio::spawn(async move {
                    if let Err(err) = run_strm_mapping(state_bg, rule, None).await {
                        tracing::warn!(rule_id = %rule_id, error = %err, "scheduled strm mapping failed");
                    }
                });
            }
        }
    });
}
