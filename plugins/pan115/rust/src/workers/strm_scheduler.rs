//! Periodic scheduler for configured `strm_schedules` rules.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::AppState;
use super::bulk_strm::{BulkStrmRequest, run_bulk_strm};

pub fn spawn_strm_scheduler(state: AppState) {
    tokio::spawn(async move {
        let mut last_run: HashMap<String, Instant> = HashMap::new();
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let cfg = state.config.read().await.clone();
            if !state.driver.capabilities().await.can_browse {
                continue;
            }
            for rule in cfg.strm_schedules {
                if !rule.enabled || rule.cloud_dir.trim().is_empty() || rule.output_dir.trim().is_empty() {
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
                let req = BulkStrmRequest {
                    mode: if rule.mode.trim().is_empty() {
                        "cache".into()
                    } else {
                        rule.mode
                    },
                    cloud_cid: if rule.cloud_cid.trim().is_empty() {
                        "0".into()
                    } else {
                        rule.cloud_cid
                    },
                    cloud_dir: rule.cloud_dir,
                    output_dir: rule.output_dir,
                    library_id: (!rule.library_id.trim().is_empty()).then_some(rule.library_id),
                    root_id: (!rule.root_id.trim().is_empty()).then_some(rule.root_id),
                    prune_stale: rule.prune_stale,
                    jump_dirs: None,
                    download_subtitles: Some(rule.download_subtitles),
                    skip_existing_strm: None,
                };
                let rule_id = rule.id;
                tokio::spawn(async move {
                    if let Err(err) = run_bulk_strm(state_bg, req).await {
                        tracing::warn!(rule_id = %rule_id, error = %err, "scheduled strm sync failed");
                    }
                });
            }
        }
    });
}
