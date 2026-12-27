use super::{Entry, Kv};
use crate::guest::wit_bindings::crawler::plugin::{
    kv,
    types::{ApiError, ErrorCode},
};
use alloc::format;

pub struct Host;
impl Kv for Host {
    type Error = ApiError;
    fn get(&self, key: &str) -> Result<Option<Entry>, ApiError> {
        Ok(kv::get(key)?.map(|entry| Entry {
            tag: entry.etag,
            value: entry.value,
        }))
    }
    fn put(&self, key: &str, bytes: &[u8], tag: &str) -> Result<(), ApiError> {
        kv::put(key, bytes, Some(tag)).map(|_| ())
    }
    fn delete(&self, key: &str, tag: &str) -> Result<(), ApiError> {
        kv::delete(key, Some(tag))
    }
    fn conflict(error: &ApiError) -> bool {
        matches!(error.code, ErrorCode::Conflict)
    }
    fn invalid(key: &str) -> ApiError {
        ApiError {
            code: ErrorCode::InvalidArgument,
            message: format!("invalid state for {key}"),
            detail: None,
            retry_after_ms: None,
            operation_id: None,
        }
    }
}
