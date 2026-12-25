//! Daily 115 points check-in worker (`proapi.115.com/android/2.0/user/points_sign`).

use std::time::Duration;

use chrono::{Local, Timelike};
use rand::Rng;

use super::{AppState, now_ms};
use crate::driver::CheckInOutcome;

pub async fn run_checkin_once(state: &AppState) -> Result<CheckInOutcome, String> {
    let day_key = Local::now().format("%Y-%m-%d").to_string();
    match state.driver.run_checkin().await {
        Ok(outcome) => {
            let status = if outcome.already_signed {
                "already_signed"
            } else {
                "signed"
            };
            let _ = state
                .state_db
                .record_checkin(&day_key, status, &outcome.message, now_ms());
            tracing::info!(day = %day_key, status = status, message = %outcome.message, "115 check-in completed");
            Ok(outcome)
        }
        Err(err) => {
            let msg = err.to_string();
            let _ = state
                .state_db
                .record_checkin(&day_key, "failed", &msg, now_ms());
            tracing::warn!(day = %day_key, error = %msg, "115 check-in failed");
            Err(msg)
        }
    }
}

pub fn spawn_checkin_scheduler(state: AppState) {
    tokio::spawn(async move {
        let mut last_day_attempted: Option<String> = None;
        let mut jitter_min: u32 = rand::thread_rng().gen_range(1..=60);
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let cfg = state.config.read().await.clone();
            if !cfg.checkin.enabled {
                continue;
            }
            let now = Local::now();
            let day_key = now.format("%Y-%m-%d").to_string();
            if last_day_attempted.as_deref() == Some(day_key.as_str()) {
                continue;
            }
            let target_hour = u32::from(cfg.checkin.hour.min(23));
            if now.hour() == target_hour && now.minute() >= jitter_min.min(59) {
                last_day_attempted = Some(day_key);
                jitter_min = rand::thread_rng().gen_range(1..=60);
                let _ = run_checkin_once(&state).await;
            }
        }
    });
}
