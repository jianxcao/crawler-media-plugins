//! A listing is valid only until its parent is changed. The request owns the
//! token while awaiting the provider, so cancelled requests need no cleanup.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

#[derive(Default)]
pub(super) struct Listings(Mutex<HashMap<String, Weak<()>>>);

pub(crate) struct Listing {
    pub(super) parent_id: String,
    token: Arc<()>,
}

impl Listings {
    pub(super) fn start(&self, parent_id: &str) -> Listing {
        let token = Arc::new(());
        let mut entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
        entries.retain(|_, token| token.strong_count() > 0);
        entries.insert(parent_id.to_owned(), Arc::downgrade(&token));
        Listing {
            parent_id: parent_id.to_owned(),
            token,
        }
    }

    // Check the request and retire it under the same database writer lock as
    // replace_children or invalidation. Unrelated directory reads stay valid.
    pub(super) fn take_current(&self, listing: &Listing) -> bool {
        let mut entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if entries
            .get(&listing.parent_id)
            .is_some_and(|token| token.ptr_eq(&Arc::downgrade(&listing.token)))
        {
            entries.remove(&listing.parent_id);
            return true;
        }
        false
    }

    pub(super) fn cancel(&self, parent_id: &str) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(parent_id);
    }

    pub(super) fn cancel_all(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}
