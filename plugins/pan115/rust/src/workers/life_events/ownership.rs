//! A path and even a pick code can be reused. An unlink must identify the same
//! regular file that was inspected before the durable intent was committed.

use std::fs::Metadata;
use std::io::ErrorKind;
use std::path::Path;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct FileVersion {
    modified: SystemTime,
    size: u64,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl FileVersion {
    fn read(meta: &Metadata) -> Result<Self, String> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            modified: meta
                .modified()
                .map_err(|e| format!("读取 STRM 修改时间失败: {e}"))?,
            size: meta.len(),
            #[cfg(unix)]
            identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
        })
    }
}

pub(super) enum Owner {
    Missing,
    Same { version: FileVersion, current: bool },
    Other,
}

/// The standalone endpoint can be addressed directly on the configured host or
/// localhost. Hosted URLs must match exactly, including the configured base path.
fn direct_link(line: &str, expected: &str, pick_code: &str) -> bool {
    let Ok(url) = Url::parse(line) else {
        return false;
    };
    let pc: String = url::form_urlencoded::byte_serialize(pick_code.as_bytes()).collect();
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.path() == format!("/play/{pc}")
        && ((matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
            && url.port().is_none())
            || Url::parse(expected).is_ok_and(|target| url.origin() == target.origin()))
}

pub(super) async fn read_owner(
    path: &Path,
    pick_code: &str,
    expected: &str,
) -> Result<Owner, String> {
    let version = match tokio::fs::symlink_metadata(path).await {
        Ok(meta) if !meta.is_file() || meta.len() > 16 * 1024 => return Ok(Owner::Other),
        Ok(meta) => FileVersion::read(&meta)?,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Owner::Missing),
        Err(e) => return Err(format!("读取 STRM 文件 {} 失败: {e}", path.display())),
    };
    let text = match tokio::fs::read_to_string(path).await {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Owner::Missing),
        Err(e) if e.kind() == ErrorKind::InvalidData => return Ok(Owner::Other),
        Err(e) => return Err(format!("读取 STRM 文件 {} 失败: {e}", path.display())),
    };
    let line = text.trim();
    let current = line == expected;
    if line.lines().count() != 1 || (!current && !direct_link(line, expected, pick_code)) {
        return Ok(Owner::Other);
    }
    Ok(Owner::Same { version, current })
}
