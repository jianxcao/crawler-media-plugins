//! Cloud mutations take a snapshot before contacting the driver. The cache is updated
//! and local STRM files are touched only for entries that still match after the call.

use std::collections::HashSet;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;

use super::{ApiResult, DeleteReq, MoveReq, RenameReq, err_json};
use crate::store::CloudEntry;
use crate::store::catalog_db::{EntryChange, valid_segment};
use crate::workers::life_events::AdminChange;
use crate::workers::{AppState, now_ms};

type ApiError = (StatusCode, Json<serde_json::Value>);

pub(super) fn local_error(error: impl ToString) -> ApiError {
    tracing::error!(error = %error.to_string(), "处理网盘缓存或 STRM 同步失败");
    err_json(
        StatusCode::INTERNAL_SERVER_ERROR,
        "处理网盘缓存或 STRM 同步失败，请检查任务日志",
    )
}

fn snapshots(
    state: &AppState,
    ids: &[String],
    parent: &str,
) -> Result<Vec<Vec<CloudEntry>>, ApiError> {
    if ids.is_empty()
        || ids.iter().any(|id| {
            id.trim() != id || id.chars().all(|ch| ch == '0') || id.chars().any(char::is_control)
        })
    {
        return Err(err_json(
            StatusCode::BAD_REQUEST,
            "请选择非根目录的有效项目",
        ));
    }
    let mut trees = Vec::new();
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            continue;
        }
        let tree = state.catalog_db.snapshot_subtree(id).map_err(local_error)?;
        if let Some(root) = tree.first()
            && (parent.is_empty() || parent == root.parent_id)
        {
            trees.push(tree);
        } else {
            if let Some(root) = tree.first() {
                state
                    .dir_cache
                    .mark_dir_dirty(&state.catalog_db, &root.parent_id)
                    .map_err(local_error)?;
            }
            tracing::warn!(
                file_id = id,
                "无法确认云端项目归属，保留本地文件并等待目录重新同步"
            );
        }
    }
    Ok(trees)
}

fn invalidate(state: &AppState, ids: &[String], parent: &str) -> Result<(), ApiError> {
    if !parent.is_empty() {
        state
            .dir_cache
            .mark_dir_dirty(&state.catalog_db, parent)
            .map_err(local_error)?;
    }
    for id in ids {
        state
            .dir_cache
            .mark_dir_dirty(&state.catalog_db, id)
            .map_err(local_error)?;
    }
    Ok(())
}

async fn apply(state: &AppState, prepared: AdminChange) -> ApiResult {
    prepared.apply(state).await.map_err(local_error)?;
    Ok(Json(serde_json::json!({"ok":true})))
}

pub(super) async fn cloud_rename(
    State(state): State<AppState>,
    Json(req): Json<RenameReq>,
) -> ApiResult {
    let _job = state.track_job();
    if !valid_segment(&req.new_name) {
        return Err(err_json(StatusCode::BAD_REQUEST, "目录或文件名称无效"));
    }
    let ids = std::slice::from_ref(&req.file_id);
    let mut trees = snapshots(&state, ids, "")?;
    let mut parent = None;
    let changes = if let Some(tree) = trees.pop() {
        let mut root = tree[0].clone();
        parent = Some(root.parent_id.clone());
        root.path.truncate(root.path.len() - root.name.len());
        root.path.push_str(&req.new_name);
        root.name = req.new_name.clone();
        root.updated_at = now_ms();
        EntryChange::relocate(tree, root)
    } else {
        Vec::new()
    };
    let prepared = AdminChange::prepare(&state, changes)
        .await
        .map_err(local_error)?;
    state
        .driver
        .rename(&req.file_id, &req.new_name)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    if let Some(parent) = parent {
        invalidate(&state, ids, &parent)?;
    } else {
        state
            .dir_cache
            .invalidate_all(&state.catalog_db)
            .map_err(local_error)?;
    }
    apply(&state, prepared).await
}

pub(super) async fn cloud_move(
    State(state): State<AppState>,
    Json(req): Json<MoveReq>,
) -> ApiResult {
    let _job = state.track_job();
    let trees = snapshots(&state, &req.file_ids, req.from_cid.trim())?;
    let destination = match req.to_cid.trim() {
        "" | "0" => Some(("0".to_owned(), String::new())),
        id => state
            .catalog_db
            .get_by_id(id)
            .map_err(local_error)?
            .filter(|e| e.is_dir)
            .map(|e| (e.file_id, e.path)),
    };
    let mut changes = Vec::new();
    let mut stale: HashSet<_> = req.file_ids.iter().cloned().collect();
    stale.insert(req.to_cid.clone());
    for tree in trees {
        let Some((id, path)) = &destination else {
            stale.extend(tree.into_iter().map(|entry| entry.parent_id));
            continue;
        };
        let mut root = tree[0].clone();
        root.parent_id = id.clone();
        root.path = format!("{path}/{}", root.name);
        root.updated_at = now_ms();
        changes.extend(EntryChange::relocate(tree, root));
    }
    let prepared = AdminChange::prepare(&state, changes)
        .await
        .map_err(local_error)?;
    state
        .driver
        .move_files(&req.to_cid, &req.file_ids)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    if req.from_cid.trim().is_empty() {
        state
            .dir_cache
            .invalidate_all(&state.catalog_db)
            .map_err(local_error)?;
    } else {
        invalidate(
            &state,
            &stale.into_iter().collect::<Vec<_>>(),
            &req.from_cid,
        )?;
    }
    apply(&state, prepared).await
}

pub(super) async fn cloud_delete(
    State(state): State<AppState>,
    Json(req): Json<DeleteReq>,
) -> ApiResult {
    let _job = state.track_job();
    let trees = snapshots(&state, &req.file_ids, req.parent_cid.trim())?;
    let missing_parent = req.parent_cid.trim().is_empty() && trees.len() < req.file_ids.len();
    let changes = trees
        .into_iter()
        .flatten()
        .map(EntryChange::Delete)
        .collect();
    let prepared = AdminChange::prepare(&state, changes)
        .await
        .map_err(local_error)?;
    state
        .driver
        .delete(&req.file_ids)
        .await
        .map_err(|e| err_json(StatusCode::BAD_GATEWAY, e))?;
    if missing_parent {
        state
            .dir_cache
            .invalidate_all(&state.catalog_db)
            .map_err(local_error)?;
    } else {
        invalidate(&state, &req.file_ids, &req.parent_cid)?;
    }
    apply(&state, prepared).await
}
