//! Typed optimistic updates shared by endpoint and task guests. Only the pure
//! merge is retried. Network fetches and command submission happen outside it.
use alloc::{string::String, vec::Vec};
use serde::{Serialize, de::DeserializeOwned};

#[cfg(target_arch = "wasm32")]
mod host;
#[cfg(test)]
pub mod test_store;
#[cfg(target_arch = "wasm32")]
pub use host::Host;

const ATTEMPTS: usize = 3;

pub struct Entry {
    pub tag: String,
    pub value: Vec<u8>,
}

pub trait Kv {
    type Error;
    fn get(&self, key: &str) -> Result<Option<Entry>, Self::Error>;
    fn put(&self, key: &str, value: &[u8], tag: &str) -> Result<(), Self::Error>;
    fn delete(&self, key: &str, tag: &str) -> Result<(), Self::Error>;
    fn conflict(error: &Self::Error) -> bool;
    fn invalid(key: &str) -> Self::Error;
}

pub fn read<T: DeserializeOwned, K: Kv>(kv: &K, key: &str) -> Result<Option<T>, K::Error> {
    kv.get(key)?
        .map(|e| serde_json::from_slice(&e.value).map_err(|_| K::invalid(key)))
        .transpose()
}

/// Revision zero is the host's create-if-absent guard. A corrupt value or a
/// failed read must never be interpreted as a missing entry.
pub fn update<T: DeserializeOwned + Serialize, R, K: Kv>(
    kv: &K,
    key: &str,
    merge: impl Fn(Option<T>) -> (T, R),
) -> Result<(T, R), K::Error> {
    let mut remaining = ATTEMPTS;
    loop {
        let current = kv.get(key)?;
        let (value, tag) = match &current {
            Some(e) => (
                Some(serde_json::from_slice(&e.value).map_err(|_| K::invalid(key))?),
                e.tag.as_str(),
            ),
            None => (None, "0"),
        };
        let (merged, result) = merge(value);
        let bytes = serde_json::to_vec(&merged).map_err(|_| K::invalid(key))?;
        if current.as_ref().is_some_and(|e| e.value == bytes) {
            return Ok((merged, result));
        }
        match kv.put(key, &bytes, tag) {
            Ok(()) => return Ok((merged, result)),
            Err(e) if remaining > 1 && K::conflict(&e) => remaining -= 1,
            Err(e) => return Err(e),
        }
    }
}
