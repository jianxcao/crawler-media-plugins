use crawler_process_plugin_sdk::{
    ActionAckRequest, ActionStore, ActionStoreError, EnqueueOutcome, PendingActionsPage,
    PluginAction,
};
use tokio::sync::broadcast;

use super::now_ms;
use crate::store::{StateDb, StoreError, UploadJobRecord};

pub(super) struct SqliteActionStore {
    pub state_db: StateDb,
    pub upload_tx: broadcast::Sender<UploadJobRecord>,
}

fn action_error(error: StoreError) -> ActionStoreError {
    match error {
        StoreError::UnknownAction => ActionStoreError::Unknown,
        StoreError::ReceiptConflict => ActionStoreError::Conflict,
        StoreError::InvalidCursor => ActionStoreError::InvalidCursor,
        error => {
            tracing::error!(%error, "读写宿主动作失败");
            ActionStoreError::Unavailable
        }
    }
}

impl ActionStore for SqliteActionStore {
    fn try_push(&self, action: PluginAction) -> Result<EnqueueOutcome, String> {
        match self.state_db.record_action(&action, now_ms()) {
            Ok(true) => Ok(EnqueueOutcome::Inserted(action)),
            Ok(false) => Ok(EnqueueOutcome::Duplicate),
            Err(error) => Err(error.to_string()),
        }
    }

    fn pending_page(
        &self,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<PendingActionsPage, ActionStoreError> {
        self.state_db
            .pending_page(cursor, limit)
            .map_err(action_error)
    }

    fn ack(&self, id: &str, ack: &ActionAckRequest) -> Result<(), ActionStoreError> {
        if let Some(job) = self
            .state_db
            .ack_action(id, ack, now_ms())
            .map_err(action_error)?
        {
            tracing::info!(job_id = %job.id, status = %job.status, "已保存宿主替换回执");
            let _ = self.upload_tx.send(job);
        }
        Ok(())
    }
}
