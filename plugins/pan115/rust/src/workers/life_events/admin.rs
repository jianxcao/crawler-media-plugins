//! The remote operation is never repeated. Replay only its verified local intent.

use super::{AppState, Intent, SyncContext, now_ms};
use crate::store::catalog_db::EntryChange;

pub(crate) struct AdminChange(Option<Intent>);

impl AdminChange {
    /// Capture the local file versions before contacting the remote service. Do not
    /// publish a durable intention to modify files until remote success is known.
    pub(crate) async fn prepare(
        state: &AppState,
        changes: Vec<EntryChange>,
    ) -> Result<Self, String> {
        if changes.is_empty() {
            return Ok(Self(None));
        }
        let cfg = state.config.read().await.clone();
        let context = SyncContext::new(state, &cfg).await;
        Ok(Self(Some(context.prepare(changes).await?)))
    }

    pub(crate) async fn apply(self, state: &AppState) -> Result<(), String> {
        let Some(intent) = self.0 else { return Ok(()) };
        let cfg = state.config.read().await.clone();
        let context = SyncContext::new(state, &cfg).await;
        let id = format!("cloud-refresh:{}", uuid::Uuid::new_v4());
        let json = serde_json::to_string(&intent).map_err(|e| e.to_string())?;
        state
            .state_db
            .save_admin_intent(&id, &json)
            .map_err(|e| e.to_string())?;
        commit(state, &context, &id, &intent, false).await
    }
}

async fn commit(
    state: &AppState,
    context: &SyncContext<'_>,
    id: &str,
    intent: &Intent,
    replay: bool,
) -> Result<(), String> {
    let action = context.execute(intent, replay, id.into()).await?;
    let publish = state
        .state_db
        .finish_admin_change(id, action.as_ref(), now_ms())
        .map_err(|e| e.to_string())?;
    if let Some(action) = action
        && publish
    {
        state.action_hub.publish_committed(action);
    }
    Ok(())
}

async fn recover(state: &AppState, id: &str) -> Result<(), String> {
    let json = state.state_db.admin_intent(id).map_err(|e| e.to_string())?;
    let intent = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let cfg = state.config.read().await.clone();
    let context = SyncContext::new(state, &cfg).await;
    commit(state, &context, id, &intent, true).await
}

/// Take an ID snapshot before serving new requests. File work runs in the background.
pub(crate) fn spawn_admin_recovery(state: AppState) {
    let ids = match state.state_db.admin_intent_ids() {
        Ok(ids) if ids.is_empty() => return,
        Ok(ids) => ids,
        Err(error) => {
            tracing::error!(%error, "读取云端操作待恢复列表失败");
            return;
        }
    };
    let job = state.track_job();
    tokio::spawn(async move {
        let _job = job;
        for id in ids {
            if let Err(error) = recover(&state, &id).await {
                tracing::error!(%id, %error, "恢复云端操作失败，保留待办至下次启动");
            }
        }
    });
}
