//! Unified 115 cloud drivers (Cookie + Open API + pure Rust OSS uploader).

pub mod cookie;
mod listing;
pub mod open_api;
pub mod open_api_auth;
pub mod open_api_fast;
pub mod oss;
pub mod rate_limit;
pub mod unified;

use serde::{Deserialize, Serialize};

pub use rate_limit::HostRateLimiter;
pub use unified::{CapabilitySummary, LinkCache, UnifiedDriver};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SpaceInfo {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub remain_bytes: u64,
    pub user_name: String,
    pub vip: bool,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloudObject {
    pub id: String,
    pub parent_id: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub sha1: String,
    pub pick_code: String,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UploadOutcome {
    pub file_id: String,
    pub pick_code: String,
    pub name: String,
    pub size: u64,
    pub sha1: String,
    pub rapid_hit: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DownloadLink {
    pub url: String,
    pub file_name: String,
    pub file_size: u64,
    pub ua_used: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CheckInOutcome {
    pub already_signed: bool,
    pub signed: bool,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RawLifeEvent {
    pub id: i64,
    pub event_type: i32,
    pub file_id: String,
    pub parent_id: String,
    pub file_name: String,
    pub update_time: i64,
    pub pick_code: String,
    pub date: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LifeEventPage {
    pub events: Vec<RawLifeEvent>,
    pub has_more: bool,
    pub next_offset: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum DriverError {
    #[error("not configured: {0}")]
    NotConfigured(&'static str),
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("crypto error: {0}")]
    Crypto(String),
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("api error ({code}): {message}")]
    Api { code: i64, message: String },
    #[error("invalid response: {0}")]
    Protocol(String),
}

/// Convert JSON string-or-number fields commonly emitted by 115 APIs into `String`.
pub fn json_val_to_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.trim().to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => {
            if *b {
                "1".into()
            } else {
                "0".into()
            }
        }
        _ => String::new(),
    }
}

/// Convert JSON string-or-number fields into `i64`.
pub fn json_val_to_i64(v: &serde_json::Value) -> i64 {
    match v {
        serde_json::Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        serde_json::Value::String(s) => s.trim().parse::<i64>().unwrap_or(0),
        serde_json::Value::Bool(true) => 1,
        _ => 0,
    }
}

/// Convert 115's mixed `state` (`true`, `1`, `"1"`, `"true"`) into `bool`.
pub fn json_state_ok(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_i64() == Some(1),
        serde_json::Value::String(s) => {
            let t = s.trim();
            t == "1" || t.eq_ignore_ascii_case("true")
        }
        _ => false,
    }
}

/// Persist the same digest that the upload protocol uses. No second full read is
/// needed on the normal upload path.
pub(crate) struct UploadDigest {
    pub file_size: u64,
    pub sha1_upper: String,
    pub pre_hash: String,
}

pub(crate) async fn hash_file_sha1(path: &std::path::Path) -> Result<UploadDigest, DriverError> {
    use sha1::{Digest, Sha1};
    use tokio::io::AsyncReadExt;

    let mut file = tokio::fs::File::open(path).await?;
    let size = file.metadata().await?.len();
    let mut full = Sha1::new();
    let mut pre = Sha1::new();
    let mut pre_rem = 128 * 1024;
    let mut read = 0_u64;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        read += n as u64;
        full.update(&buf[..n]);
        if pre_rem > 0 {
            let take = n.min(pre_rem);
            pre.update(&buf[..take]);
            pre_rem -= take;
        }
    }
    let full_hex = hex::encode_upper(full.finalize());
    let pre_hex = hex::encode_upper(pre.finalize());
    if size != read {
        return Err(DriverError::Protocol("文件在读取过程中变化".into()));
    }
    Ok(UploadDigest {
        file_size: size,
        sha1_upper: full_hex,
        pre_hash: pre_hex,
    })
}

/// Compute uppercase SHA-1 hex digest of an inclusive byte range `[start, end]`.
pub async fn hash_file_range_sha1(
    path: &std::path::Path,
    start: u64,
    end: u64,
) -> Result<String, DriverError> {
    use sha1::{Digest, Sha1};
    use tokio::io::{AsyncReadExt, AsyncSeekExt};

    if end < start {
        return Err(DriverError::Protocol("invalid sign_check range".into()));
    }
    let mut file = tokio::fs::File::open(path).await?;
    file.seek(std::io::SeekFrom::Start(start)).await?;
    let mut remaining = end - start + 1;
    let mut hasher = Sha1::new();
    let mut buf = vec![0u8; 64 * 1024];
    while remaining > 0 {
        let to_read = (remaining as usize).min(buf.len());
        let n = file.read(&mut buf[..to_read]).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        remaining -= n as u64;
    }
    Ok(hex::encode_upper(hasher.finalize()))
}
