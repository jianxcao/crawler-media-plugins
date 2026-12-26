//! Bounded in-memory structured `tracing` ring buffer for `cm.pan115`.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

pub const DEFAULT_LOG_CAPACITY: usize = 1500;
const ALLOWED_LEVELS: &[&str] = &["debug", "info", "warn", "error"];

type ReloadFn = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// Runtime-adjustable tracing log level shared between `main.rs` and admin HTTP handlers.
#[derive(Clone)]
pub struct LogLevelControl {
    current: Arc<Mutex<String>>,
    reload_fn: Option<ReloadFn>,
}

impl LogLevelControl {
    pub fn new_noop(initial: &str) -> Self {
        Self {
            current: Arc::new(Mutex::new(normalize_level(initial).unwrap_or("info").to_string())),
            reload_fn: None,
        }
    }

    pub fn with_reload<F>(initial: &str, reload_fn: F) -> Self
    where
        F: Fn(&str) -> Result<(), String> + Send + Sync + 'static,
    {
        Self {
            current: Arc::new(Mutex::new(normalize_level(initial).unwrap_or("info").to_string())),
            reload_fn: Some(Arc::new(reload_fn)),
        }
    }

    pub fn current(&self) -> String {
        self.current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_level(&self, level: &str) -> Result<String, String> {
        let Some(norm) = normalize_level(level) else {
            return Err(format!(
                "不支持的日志级别：{level}（仅支持 debug / info / warn / error）"
            ));
        };
        if let Some(ref f) = self.reload_fn {
            f(norm)?;
        }
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = norm.to_string();
        Ok(norm.to_string())
    }
}

impl Default for LogLevelControl {
    fn default() -> Self {
        Self::new_noop("info")
    }
}

fn normalize_level(raw: &str) -> Option<&'static str> {
    let lower = raw.trim().to_ascii_lowercase();
    ALLOWED_LEVELS
        .iter()
        .copied()
        .find(|candidate| *candidate == lower.as_str())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LogField {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LogEntry {
    pub id: u64,
    pub ts_ms: i64,
    pub level: String,
    pub target: String,
    pub message: String,
    pub fields: Vec<LogField>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LogQueryResult {
    pub items: Vec<LogEntry>,
    pub total: usize,
    pub latest_id: u64,
}

struct LogBufferInner {
    capacity: usize,
    next_id: u64,
    entries: VecDeque<LogEntry>,
}

#[derive(Clone)]
pub struct LogBuffer {
    inner: Arc<Mutex<LogBufferInner>>,
}

impl LogBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(LogBufferInner {
                capacity: capacity.max(16),
                next_id: 1,
                entries: VecDeque::new(),
            })),
        }
    }

    pub fn layer(&self) -> LogBufferLayer {
        LogBufferLayer {
            buffer: self.clone(),
        }
    }

    pub fn push(&self, level: &str, target: &str, message: String, fields: Vec<LogField>) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let id = guard.next_id;
        guard.next_id = guard.next_id.saturating_add(1);
        let entry = LogEntry {
            id,
            ts_ms: chrono::Utc::now().timestamp_millis(),
            level: level.to_ascii_uppercase(),
            target: target.to_string(),
            message,
            fields,
        };
        if guard.entries.len() >= guard.capacity {
            guard.entries.pop_front();
        }
        guard.entries.push_back(entry);
    }

    pub fn query(
        &self,
        limit: usize,
        level: Option<&str>,
        q: Option<&str>,
        since_id: Option<u64>,
    ) -> LogQueryResult {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let latest_id = guard.entries.back().map(|e| e.id).unwrap_or(0);
        let level_filter = level
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("ALL"))
            .map(str::to_ascii_uppercase);
        let needle = q
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let cap = limit.clamp(1, 1000);

        let matched: Vec<LogEntry> = guard
            .entries
            .iter()
            .filter(|e| {
                if let Some(min_id) = since_id
                    && e.id <= min_id
                {
                    return false;
                }
                if let Some(ref lvl) = level_filter
                    && &e.level != lvl
                {
                    return false;
                }
                if let Some(ref q_low) = needle {
                    if e.message.to_ascii_lowercase().contains(q_low) {
                        return true;
                    }
                    if e.target.to_ascii_lowercase().contains(q_low) {
                        return true;
                    }
                    return e.fields.iter().any(|f| {
                        f.key.to_ascii_lowercase().contains(q_low)
                            || f.value.to_ascii_lowercase().contains(q_low)
                    });
                }
                true
            })
            .cloned()
            .collect();

        let total = matched.len();
        let start = total.saturating_sub(cap);
        LogQueryResult {
            items: matched[start..].to_vec(),
            total,
            latest_id,
        }
    }

    pub fn clear(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.entries.clear();
    }
}

impl Default for LogBuffer {
    fn default() -> Self {
        Self::new(DEFAULT_LOG_CAPACITY)
    }
}

pub struct LogBufferLayer {
    buffer: LogBuffer,
}

impl<S: Subscriber> Layer<S> for LogBufferLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        self.buffer
            .push(meta.level().as_str(), meta.target(), visitor.message, visitor.fields);
    }
}

#[derive(Default)]
struct FieldVisitor {
    message: String,
    fields: Vec<LogField>,
}

impl FieldVisitor {
    fn record_pair(&mut self, name: &str, value: String) {
        if name == "message" {
            self.message = value;
        } else {
            self.fields.push(LogField {
                key: name.to_string(),
                value,
            });
        }
    }
}

impl Visit for FieldVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.record_pair(field.name(), value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let rendered = format!("{value:?}");
        let cleaned = strip_outer_quotes(&rendered).to_string();
        self.record_pair(field.name(), cleaned);
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.record_pair(field.name(), value.to_string());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.record_pair(field.name(), value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.record_pair(field.name(), value.to_string());
    }
}

fn strip_outer_quotes(s: &str) -> &str {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    #[test]
    fn ring_buffer_evicts_oldest_and_filters_accurately() {
        let buf = LogBuffer::new(16);
        for i in 0..20 {
            let lvl = if i % 5 == 0 { "WARN" } else { "INFO" };
            buf.push(
                lvl,
                "cm_pan115::test",
                format!("event {i}"),
                vec![LogField {
                    key: "cloud_dir".into(),
                    value: if i % 2 == 0 { "/test".into() } else { "/other".into() },
                }],
            );
        }

        let all = buf.query(100, None, None, None);
        assert_eq!(all.total, 16);
        assert_eq!(all.items.first().unwrap().message, "event 4");
        assert_eq!(all.latest_id, 20);

        let warns = buf.query(100, Some("warn"), None, None);
        assert_eq!(warns.total, 3); // 5, 10, 15

        let search = buf.query(100, None, Some("/test"), None);
        assert_eq!(search.total, 8);

        let since = buf.query(100, None, None, Some(18));
        assert_eq!(since.total, 2);
        assert_eq!(since.items[0].id, 19);
        assert_eq!(since.items[1].id, 20);

        buf.clear();
        assert_eq!(buf.query(100, None, None, None).total, 0);
    }

    #[test]
    fn tracing_layer_captures_message_and_structured_fields() {
        let buf = LogBuffer::new(32);
        let subscriber = tracing_subscriber::registry().with(buf.layer());
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(cloud_dir = "/test", files = 3u64, ok = true, "sync completed");
            tracing::warn!(error = "timeout", "retry later");
        });

        let res = buf.query(10, None, None, None);
        assert_eq!(res.total, 2);
        let first = &res.items[0];
        assert_eq!(first.level, "INFO");
        assert_eq!(first.message, "sync completed");
        assert!(first.fields.contains(&LogField {
            key: "cloud_dir".into(),
            value: "/test".into(),
        }));
        assert!(first.fields.contains(&LogField {
            key: "files".into(),
            value: "3".into(),
        }));
        assert!(first.fields.contains(&LogField {
            key: "ok".into(),
            value: "true".into(),
        }));

        let second = &res.items[1];
        assert_eq!(second.level, "WARN");
        assert_eq!(second.message, "retry later");
    }

    #[test]
    fn log_level_control_validates_and_invokes_reload_callback() {
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen_cb = seen.clone();
        let ctrl = LogLevelControl::with_reload("info", move |lvl| {
            seen_cb.lock().unwrap().push(lvl.to_string());
            Ok(())
        });
        assert_eq!(ctrl.current(), "info");
        assert_eq!(ctrl.set_level("DEBUG").unwrap(), "debug");
        assert_eq!(ctrl.current(), "debug");
        assert!(ctrl.set_level("verbose").is_err());
        assert_eq!(ctrl.current(), "debug");
        assert_eq!(*seen.lock().unwrap(), vec!["debug".to_string()]);
    }
}
