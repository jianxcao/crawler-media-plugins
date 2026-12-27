//! A deterministic concurrent writer that commits between a read and a CAS.
use super::{Entry, Kv};
use std::{cell::RefCell, collections::BTreeMap};

#[derive(Default)]
pub struct TestStore {
    values: RefCell<BTreeMap<String, (u64, Vec<u8>)>>,
    concurrent: RefCell<BTreeMap<String, Vec<u8>>>,
    pub blocked: Option<&'static str>,
}

impl TestStore {
    pub fn race(&self, key: &str, value: &impl serde::Serialize) {
        self.concurrent
            .borrow_mut()
            .insert(key.to_string(), serde_json::to_vec(value).unwrap());
    }
    pub fn seed(&self, key: &str, value: &impl serde::Serialize) {
        self.values
            .borrow_mut()
            .insert(key.to_string(), (1, serde_json::to_vec(value).unwrap()));
    }
    fn check(&self, key: &str, tag: &str) -> Result<(), &'static str> {
        if let Some(error) = self.blocked {
            return Err(error);
        }
        let mut rows = self.values.borrow_mut();
        let rev = rows.get(key).map_or(0, |r| r.0);
        if let Some(next) = self.concurrent.borrow_mut().remove(key) {
            rows.insert(key.to_string(), (rev + 1, next));
            return Err("conflict");
        }
        if rev.to_string() != tag {
            return Err("stale version");
        }
        Ok(())
    }
}

impl Kv for TestStore {
    type Error = &'static str;
    fn get(&self, key: &str) -> Result<Option<Entry>, Self::Error> {
        Ok(self.values.borrow().get(key).map(|(rev, bytes)| Entry {
            tag: rev.to_string(),
            value: bytes.clone(),
        }))
    }
    fn put(&self, key: &str, bytes: &[u8], tag: &str) -> Result<(), Self::Error> {
        self.check(key, tag)?;
        self.values.borrow_mut().insert(
            key.into(),
            (tag.parse::<u64>().unwrap() + 1, bytes.to_vec()),
        );
        Ok(())
    }
    fn delete(&self, key: &str, tag: &str) -> Result<(), Self::Error> {
        self.check(key, tag)?;
        self.values.borrow_mut().remove(key);
        Ok(())
    }
    fn conflict(error: &Self::Error) -> bool {
        *error == "conflict"
    }
    fn invalid(_key: &str) -> Self::Error {
        "invalid JSON"
    }
}
