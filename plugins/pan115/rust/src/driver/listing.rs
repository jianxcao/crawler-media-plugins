//! A partial or inconsistent directory is insufficient evidence for pruning
//! local files or reconciling an interrupted upload.
use std::collections::HashSet;

use serde_json::Value;

use super::{DriverError, json_val_to_string};

#[derive(Default)]
pub(super) struct DirectoryPages {
    seen: HashSet<String>,
    count: Option<usize>,
}

impl DirectoryPages {
    pub(super) fn read<'a>(
        &mut self,
        json: &'a Value,
        requested: &str,
    ) -> Result<&'a [Value], DriverError> {
        check_parent(json.get("cid"), requested)?;
        if let Some(offset) = number(json, "offset")?
            && offset != self.seen.len()
        {
            return Err(DriverError::Protocol("unexpected directory offset".into()));
        }
        if let Some(total) = number(json, "count")? {
            if self.count.is_some_and(|old| old != total) {
                return Err(DriverError::Protocol(
                    "directory changed during listing".into(),
                ));
            }
            self.count = Some(total);
        }
        let rows = json
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| DriverError::Protocol("missing directory entries".into()))?;
        let next = self.seen.len() + rows.len();
        if self
            .count
            .is_some_and(|total| next > total || (rows.is_empty() && next < total))
        {
            return Err(DriverError::Protocol("incomplete directory listing".into()));
        }
        Ok(rows)
    }

    pub(super) fn record(
        &mut self,
        id: &str,
        parent: Option<&Value>,
        requested: &str,
    ) -> Result<(), DriverError> {
        check_parent(parent, requested)?;
        if id.is_empty() || !self.seen.insert(id.to_owned()) {
            return Err(DriverError::Protocol(
                "missing or repeated directory entry ID".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn complete(&self, received: usize, limit: usize) -> bool {
        self.count
            .map_or(received < limit, |total| self.seen.len() == total)
    }
}

fn check_parent(reported: Option<&Value>, requested: &str) -> Result<(), DriverError> {
    if let Some(id) = reported
        && json_val_to_string(id) != requested
    {
        return Err(DriverError::Protocol("directory parent changed".into()));
    }
    Ok(())
}

fn number(page: &Value, field: &str) -> Result<Option<usize>, DriverError> {
    page.get(field)
        .map(|v| {
            json_val_to_string(v)
                .parse()
                .map_err(|_| DriverError::Protocol(format!("invalid directory {field}")))
        })
        .transpose()
}
