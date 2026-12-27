//! Pluggable action queue + SSE broadcast hub for `/actions/*`.

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::Stream;
use serde::Deserialize;
use tokio::sync::broadcast;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;

use crate::protocol::{ActionAckRequest, PendingActionsResponse, PluginAction, validate_action_id};

/// Page returned by [`ActionStore::pending_page`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingActionsPage {
    pub items: Vec<PluginAction>,
    pub next_cursor: Option<String>,
}

/// Outcome returned by [`ActionStore::try_push`] inside a single atomic check-and-insert.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum EnqueueOutcome {
    /// Stored as a brand-new pending action; `ActionHub` should broadcast this value.
    Inserted(PluginAction),
    /// Identical pending action already existed; idempotent success with no broadcast.
    Duplicate,
}

/// Report a failed page or receipt without making an unavailable store look empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ActionStoreError {
    #[error("invalid action cursor")]
    InvalidCursor,
    #[error("unknown action")]
    Unknown,
    #[error("conflicting action receipt")]
    Conflict,
    #[error("action storage unavailable")]
    Unavailable,
}

impl From<ActionStoreError> for StatusCode {
    fn from(error: ActionStoreError) -> Self {
        match error {
            ActionStoreError::InvalidCursor => Self::BAD_REQUEST,
            ActionStoreError::Unknown => Self::NOT_FOUND,
            ActionStoreError::Conflict => Self::CONFLICT,
            ActionStoreError::Unavailable => Self::SERVICE_UNAVAILABLE,
        }
    }
}

/// Persistent or in-memory backing store for outbound host actions.
pub trait ActionStore: Send + Sync + 'static {
    /// Atomically validate/deduplicate/insert `action` in one critical section or transaction.
    ///
    /// Returns [`EnqueueOutcome::Inserted`] only when a new pending row was actually written,
    /// [`EnqueueOutcome::Duplicate`] when an identical pending action already exists, or an
    /// error when the ID is invalid, conflicts with a different pending action, or storage fails.
    fn try_push(&self, action: PluginAction) -> Result<EnqueueOutcome, String>;
    fn pending_page(
        &self,
        after_cursor: Option<&str>,
        limit: usize,
    ) -> Result<PendingActionsPage, ActionStoreError>;
    fn ack(&self, action_id: &str, ack: &ActionAckRequest) -> Result<(), ActionStoreError>;
}

struct StoredAction {
    seq: u64,
    action: PluginAction,
}

#[derive(Default)]
struct MemoryQueueState {
    next_seq: u64,
    entries: VecDeque<StoredAction>,
    receipts: HashMap<String, (PluginAction, ActionAckRequest)>,
}

/// Default in-memory queue (useful for fixtures and lightweight plugins).
#[derive(Default)]
pub struct MemoryActionStore {
    queue: Mutex<MemoryQueueState>,
}

impl ActionStore for MemoryActionStore {
    fn try_push(&self, action: PluginAction) -> Result<EnqueueOutcome, String> {
        validate_action_id(action.action_id())?;
        let mut q = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((original, _)) = q.receipts.get(action.action_id()) {
            return if original == &action {
                Ok(EnqueueOutcome::Duplicate)
            } else {
                Err("conflicting acknowledged action".into())
            };
        }
        if let Some(existing) = q
            .entries
            .iter()
            .find(|e| e.action.action_id() == action.action_id())
        {
            return if existing.action == action {
                Ok(EnqueueOutcome::Duplicate)
            } else {
                Err(format!(
                    "conflicting pending action for id {:?}",
                    action.action_id()
                ))
            };
        }
        q.next_seq = q.next_seq.saturating_add(1);
        let seq = q.next_seq;
        q.entries.push_back(StoredAction {
            seq,
            action: action.clone(),
        });
        Ok(EnqueueOutcome::Inserted(action))
    }

    fn pending_page(
        &self,
        after_cursor: Option<&str>,
        limit: usize,
    ) -> Result<PendingActionsPage, ActionStoreError> {
        let limit = limit.clamp(1, 200);
        let after_seq = after_cursor
            .map(str::parse::<u64>)
            .transpose()
            .map_err(|_| ActionStoreError::InvalidCursor)?
            .unwrap_or(0);
        let q = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        let mut matches = q
            .entries
            .iter()
            .filter(|e| e.seq > after_seq)
            .take(limit.saturating_add(1));
        let mut items = Vec::with_capacity(limit);
        let mut last_seq = None;
        let mut has_more = false;
        for _ in 0..limit {
            let Some(entry) = matches.next() else {
                break;
            };
            last_seq = Some(entry.seq);
            items.push(entry.action.clone());
        }
        if matches.next().is_some() {
            has_more = true;
        }
        Ok(PendingActionsPage {
            items,
            next_cursor: if has_more {
                last_seq.map(|s| s.to_string())
            } else {
                None
            },
        })
    }

    fn ack(&self, action_id: &str, ack: &ActionAckRequest) -> Result<(), ActionStoreError> {
        let mut q = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((_, previous)) = q.receipts.get(action_id) {
            return if previous == ack {
                Ok(())
            } else {
                Err(ActionStoreError::Conflict)
            };
        }
        let entry = q
            .entries
            .iter()
            .position(|e| e.action.action_id() == action_id)
            .and_then(|pos| q.entries.remove(pos))
            .ok_or(ActionStoreError::Unknown)?;
        q.receipts
            .insert(action_id.into(), (entry.action, ack.clone()));
        Ok(())
    }
}

/// Coordinates action persistence, SSE live streaming, and host acknowledgements.
#[derive(Clone)]
pub struct ActionHub {
    store: Arc<dyn ActionStore>,
    tx: broadcast::Sender<PluginAction>,
}

impl Default for ActionHub {
    fn default() -> Self {
        Self::new(Arc::new(MemoryActionStore::default()))
    }
}

impl ActionHub {
    pub fn new(store: Arc<dyn ActionStore>) -> Self {
        let (tx, _) = broadcast::channel(128);
        Self { store, tx }
    }

    /// Validate, persist, and broadcast only newly inserted actions to SSE subscribers.
    pub fn try_enqueue(&self, action: PluginAction) -> Result<(), String> {
        validate_action_id(action.action_id())?;
        match self.store.try_push(action)? {
            EnqueueOutcome::Inserted(stored) => {
                self.publish_committed(stored);
                Ok(())
            }
            EnqueueOutcome::Duplicate => Ok(()),
        }
    }

    /// Broadcast an action newly inserted by the caller's own committed transaction.
    /// The durable queue remains authoritative when no subscriber is listening.
    pub fn publish_committed(&self, action: PluginAction) {
        let _ = self.tx.send(action);
    }

    pub fn pending(&self, limit: usize) -> Result<Vec<PluginAction>, ActionStoreError> {
        Ok(self.store.pending_page(None, limit)?.items)
    }

    pub fn pending_page(
        &self,
        after_cursor: Option<&str>,
        limit: usize,
    ) -> Result<PendingActionsPage, ActionStoreError> {
        self.store.pending_page(after_cursor, limit)
    }

    pub fn ack(&self, action_id: &str, ack: &ActionAckRequest) -> Result<(), ActionStoreError> {
        self.store.ack(action_id, ack)
    }

    /// Axum router implementing `/actions/stream`, `/actions/pending`, and `/actions/{action_id}/ack`.
    pub fn router(&self) -> Router {
        Router::new()
            .route("/actions/stream", get(stream_actions))
            .route("/actions/pending", get(list_pending))
            .route("/actions/{action_id}/ack", post(ack_action))
            .with_state(self.clone())
    }
}

#[derive(Deserialize)]
struct PendingQuery {
    limit: Option<usize>,
    cursor: Option<String>,
}

async fn list_pending(
    State(hub): State<ActionHub>,
    Query(query): Query<PendingQuery>,
) -> Result<Json<PendingActionsResponse>, StatusCode> {
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let page = hub.pending_page(query.cursor.as_deref(), limit)?;
    Ok(Json(PendingActionsResponse {
        items: page.items,
        next_cursor: page.next_cursor,
    }))
}

async fn ack_action(
    State(hub): State<ActionHub>,
    Path(action_id): Path<String>,
    Json(ack): Json<ActionAckRequest>,
) -> StatusCode {
    match hub.ack(&action_id, &ack) {
        Ok(()) => StatusCode::OK,
        Err(error) => error.into(),
    }
}

async fn stream_actions(
    State(hub): State<ActionHub>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = hub.tx.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|item| {
        let action = item.ok()?;
        let id = action.action_id().to_string();
        let data = serde_json::to_string(&action).ok()?;
        Some(Ok(Event::default().id(id).event("action").data(data)))
    });
    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(20))
            .text("keepalive"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::LibraryRefreshAction;

    fn refresh_action(id: &str) -> PluginAction {
        PluginAction::LibraryRefresh(LibraryRefreshAction {
            action_id: id.into(),
            library_id: Some("lib-1".into()),
            root_id: None,
            relative_paths: vec![],
            paths: vec![],
        })
    }

    #[test]
    fn memory_action_store_paginates_by_monotonic_seq_even_after_ack() {
        let store = MemoryActionStore::default();
        for i in 1..=5 {
            store.try_push(refresh_action(&format!("act-{i}"))).unwrap();
        }
        let p1 = store.pending_page(None, 2).unwrap();
        assert_eq!(
            p1.items
                .iter()
                .map(PluginAction::action_id)
                .collect::<Vec<_>>(),
            vec!["act-1", "act-2"]
        );
        let cursor = p1.next_cursor.clone().expect("first page has next_cursor");

        // Acking the cursor item must not lose or duplicate subsequent entries.
        store
            .ack(
                "act-2",
                &ActionAckRequest {
                    outcome: crate::protocol::ActionAckOutcome::Applied,
                    detail: None,
                },
            )
            .unwrap();
        let p2 = store.pending_page(Some(&cursor), 2).unwrap();
        assert_eq!(
            p2.items
                .iter()
                .map(PluginAction::action_id)
                .collect::<Vec<_>>(),
            vec!["act-3", "act-4"]
        );
        let cursor2 = p2.next_cursor.expect("second page has next_cursor");

        let p3 = store.pending_page(Some(&cursor2), 2).unwrap();
        assert_eq!(
            p3.items
                .iter()
                .map(PluginAction::action_id)
                .collect::<Vec<_>>(),
            vec!["act-5"]
        );
        assert!(p3.next_cursor.is_none());
    }

    #[test]
    fn action_hub_validates_action_ids_before_enqueue() {
        let hub = ActionHub::new(Arc::new(MemoryActionStore::default()));
        for invalid in ["", ".", "..", "bad\nid", "bad\0id", "bad\tid"] {
            assert!(
                hub.try_enqueue(refresh_action(invalid)).is_err(),
                "expected invalid action_id to be rejected: {invalid:?}"
            );
        }
        assert!(hub.pending(10).unwrap().is_empty());

        for valid in ["batch 2", "中文动作", "a%20b", "a b", "100%", "dir/leaf"] {
            assert!(
                hub.try_enqueue(refresh_action(valid)).is_ok(),
                "expected valid action_id to be accepted: {valid:?}"
            );
        }
        assert_eq!(hub.pending(20).unwrap().len(), 6);
    }

    #[tokio::test]
    async fn router_acks_percent_encoded_action_ids_without_collision() {
        use http_body_util::Full;
        use hyper::body::Bytes;
        use hyper_util::rt::TokioIo;
        use tokio::net::TcpListener;

        let hub = ActionHub::new(Arc::new(MemoryActionStore::default()));
        let ids = ["batch 2", "中文动作", "a%20b", "a b", "100%", "dir/leaf"];
        for id in ids {
            hub.try_enqueue(refresh_action(id)).unwrap();
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = hub.router();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let cases = [
            ("/actions/batch%202/ack", "batch 2"),
            (
                "/actions/%E4%B8%AD%E6%96%87%E5%8A%A8%E4%BD%9C/ack",
                "中文动作",
            ),
            ("/actions/a%2520b/ack", "a%20b"),
            ("/actions/100%25/ack", "100%"),
            ("/actions/dir%2Fleaf/ack", "dir/leaf"),
        ];
        for (uri, target) in cases {
            let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
            let io = TokioIo::new(stream);
            let (mut sender, conn) = hyper::client::conn::http1::handshake(io).await.unwrap();
            let conn_task = tokio::spawn(conn);
            let body = serde_json::to_vec(&ActionAckRequest {
                outcome: crate::protocol::ActionAckOutcome::Applied,
                detail: None,
            })
            .unwrap();
            let req = hyper::Request::builder()
                .method("POST")
                .uri(uri)
                .header("host", addr.to_string())
                .header("content-type", "application/json")
                .body(Full::new(Bytes::from(body)))
                .unwrap();
            let resp = sender.send_request(req).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "uri={uri} target={target}");
            drop(sender);
            let _ = conn_task.await;
            let remaining: Vec<String> = hub
                .pending(20)
                .unwrap()
                .into_iter()
                .map(|a| a.action_id().to_string())
                .collect();
            assert!(
                !remaining.iter().any(|id| id == target),
                "target still pending: {target} remaining={remaining:?}"
            );
            if target == "a%20b" {
                assert!(
                    remaining.iter().any(|id| id == "a b"),
                    "decoding must not collide with raw 'a b': remaining={remaining:?}"
                );
            }
        }
        server.abort();
        let remaining: Vec<String> = hub
            .pending(20)
            .unwrap()
            .into_iter()
            .map(|a| a.action_id().to_string())
            .collect();
        assert_eq!(remaining, vec!["a b"]);
    }
}
