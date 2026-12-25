//! Per-host QPS rate limiter matching `pan-302`'s `url_rate.go` pacing semantics.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::Mutex;
use tokio::time::Instant;
use url::Url;

pub struct HostRateLimiter {
    interval_ms: AtomicU64,
    next_allowed: Mutex<HashMap<String, Instant>>,
}

impl HostRateLimiter {
    pub fn new(qps: f64) -> Self {
        Self {
            interval_ms: AtomicU64::new(qps_to_interval_ms(qps)),
            next_allowed: Mutex::new(HashMap::new()),
        }
    }

    pub fn set_qps(&self, qps: f64) {
        self.interval_ms.store(qps_to_interval_ms(qps), Ordering::Relaxed);
    }

    pub fn qps(&self) -> f64 {
        let ms = self.interval_ms.load(Ordering::Relaxed).max(1);
        1000.0 / ms as f64
    }

    pub async fn wait_for_url(&self, raw_url: &str) {
        let interval = Duration::from_millis(self.interval_ms.load(Ordering::Relaxed).max(1));
        let key = url_bucket_key(raw_url);
        let wake_at = {
            let mut map = self.next_allowed.lock().await;
            let now = Instant::now();
            let slot = map.get(&key).copied().unwrap_or(now);
            let scheduled = if slot > now { slot } else { now };
            map.insert(key, scheduled + interval);
            scheduled
        };
        let now = Instant::now();
        if wake_at > now {
            tokio::time::sleep_until(wake_at).await;
        }
    }
}

fn qps_to_interval_ms(qps: f64) -> u64 {
    let clamped = qps.clamp(0.1, 20.0);
    (1000.0 / clamped).round().max(1.0) as u64
}

fn url_bucket_key(raw_url: &str) -> String {
    match Url::parse(raw_url) {
        Ok(u) if u.host_str().is_some() => {
            format!("{}://{}", u.scheme(), u.host_str().unwrap_or_default())
        }
        _ => "DEFAULT".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn limiter_spaces_consecutive_requests_and_updates_qps() {
        let limiter = HostRateLimiter::new(20.0); // 50ms interval
        let t0 = Instant::now();
        limiter.wait_for_url("https://webapi.115.com/files").await;
        limiter.wait_for_url("https://webapi.115.com/files").await;
        assert!(t0.elapsed() >= Duration::from_millis(40));

        // Different host uses an independent bucket.
        let t1 = Instant::now();
        limiter.wait_for_url("https://proapi.115.com/open/ufile/files").await;
        assert!(t1.elapsed() < Duration::from_millis(35));

        limiter.set_qps(10.0);
        assert!((limiter.qps() - 10.0).abs() < 0.1);
    }
}
