//! Resolve the affected IDs before creating a durable intent. In particular, a delayed
//! deletion must never derive ownership from a guessed path or an unrelated listing.

use std::collections::HashSet;

use super::{AppState, LifeEventItem, Pan115Config, best_life_event_rule, normalized_jump_dirs};
use crate::driver::cookie::life_events::{
    LIFE_EVENT_COPY_FOLDER, LIFE_EVENT_DELETE_FILE, LIFE_EVENT_FOLDER_RENAME, LIFE_EVENT_NEW_FOLDER,
};
use crate::store::CloudEntry;
use crate::store::catalog_db::{EntryChange, valid_segment};
use crate::workers::bulk_strm::should_skip_path;
use crate::workers::cache_dir::join_cloud_path;

pub(super) async fn plan(
    state: &AppState,
    cfg: &Pan115Config,
    item: &LifeEventItem,
) -> Result<Vec<EntryChange>, String> {
    let entries = state
        .catalog_db
        .snapshot_subtree(&item.file_id)
        .map_err(|e| e.to_string())?;
    let previous = entries.first();
    if matches!(item.file_id.trim(), "" | "0")
        || !valid_segment(&item.file_name)
        || (previous.is_none()
            && state
                .catalog_db
                .get_by_id(&item.file_id)
                .map_err(|e| e.to_string())?
                .is_some())
    {
        return defer_cleanup(state, item, previous);
    }
    if item.event_type == LIFE_EVENT_DELETE_FILE {
        if !previous.is_some_and(|entry| {
            entry.parent_id == item.parent_id
                && entry.name == item.file_name
                && (entry.is_dir || item.pick_code.is_empty() || entry.pick_code == item.pick_code)
        }) {
            return defer_cleanup(state, item, previous);
        }
        return Ok(entries.into_iter().map(EntryChange::Delete).collect());
    }
    let folder = matches!(
        item.event_type,
        LIFE_EVENT_NEW_FOLDER | LIFE_EVENT_COPY_FOLDER | LIFE_EVENT_FOLDER_RENAME
    ) || previous.is_some_and(|entry| entry.is_dir);
    if previous.is_some_and(|entry| entry.is_dir != folder) {
        return defer_cleanup(state, item, previous);
    }
    let root = if folder
        && (item.event_type == LIFE_EVENT_NEW_FOLDER || matches!(item.parent_id.as_str(), "0" | ""))
    {
        // 115 reports parent_id=0 for some nested folders. Do not fabricate a root row.
        resolve_folder(state, &item.file_id).await?
    } else {
        let parent = resolve_parent(state, &item.parent_id).await?;
        let pick_code = if folder {
            String::new()
        } else if !item.pick_code.is_empty() {
            item.pick_code.clone()
        } else {
            previous
                .map(|entry| entry.pick_code.clone())
                .unwrap_or_default()
        };
        CloudEntry {
            file_id: item.file_id.clone(),
            parent_id: item.parent_id.clone(),
            name: item.file_name.clone(),
            path: join_cloud_path(&parent, &item.file_name),
            is_dir: folder,
            size: previous.map_or(0, |entry| entry.size),
            sha1: previous.map(|entry| entry.sha1.clone()).unwrap_or_default(),
            pick_code,
            updated_at: item.update_time,
        }
    };
    let sync_subtree = folder
        && item.event_type != LIFE_EVENT_NEW_FOLDER
        && (item.event_type == LIFE_EVENT_COPY_FOLDER || entries.len() <= 1);
    let mut changes = EntryChange::relocate(entries, root.clone());
    if sync_subtree && let Some(rule) = best_life_event_rule(cfg, &root.path) {
        let skipped = normalized_jump_dirs(cfg, rule);
        include_subtree(state, root, &skipped, &mut changes).await?;
    }
    Ok(changes)
}

fn defer_cleanup(
    state: &AppState,
    item: &LifeEventItem,
    previous: Option<&CloudEntry>,
) -> Result<Vec<EntryChange>, String> {
    for id in [
        Some(&item.parent_id),
        Some(&item.file_id),
        previous.map(|entry| &entry.parent_id),
    ]
    .into_iter()
    .flatten()
    {
        state
            .catalog_db
            .invalidate_dir(id)
            .map_err(|e| e.to_string())?;
    }
    tracing::warn!(
        event_id = item.event_id,
        file_id = item.file_id,
        "生活事件归属不明，保留文件并使相关目录缓存失效"
    );
    Ok(Vec::new())
}

async fn resolve_parent(state: &AppState, id: &str) -> Result<String, String> {
    if id == "0" {
        return Ok("/".into());
    }
    if let Some(parent) = state.catalog_db.get_by_id(id).map_err(|e| e.to_string())?
        && parent.is_dir
        && parent.path.starts_with('/')
    {
        return Ok(parent.path);
    }
    let parent = resolve_folder(state, id).await?;
    cache_missing_folders(state, std::iter::once(parent.clone()))?;
    Ok(parent.path)
}

async fn resolve_folder(state: &AppState, id: &str) -> Result<CloudEntry, String> {
    let mut chain = state
        .driver
        .resolve_folder_ancestors(id)
        .await
        .map_err(|e| format!("解析生活事件目录 {id} 失败: {e}"))?;
    let folder = chain
        .pop()
        .filter(|e| e.is_dir && e.file_id == id)
        .ok_or_else(|| format!("生活事件目录 {id} 的祖先信息不完整"))?;
    cache_missing_folders(state, chain.into_iter())?;
    Ok(folder)
}

fn cache_missing_folders(
    state: &AppState,
    folders: impl Iterator<Item = CloudEntry>,
) -> Result<(), String> {
    let mut missing = Vec::new();
    for folder in folders {
        match state
            .catalog_db
            .get_by_id(&folder.file_id)
            .map_err(|e| e.to_string())?
        {
            None => missing.push(EntryChange::Add(folder)),
            Some(entry)
                if !entry.is_dir
                    || entry.path != folder.path
                    || entry.parent_id != folder.parent_id =>
            {
                state
                    .catalog_db
                    .invalidate_dir(&entry.parent_id)
                    .map_err(|e| e.to_string())?;
                return Err(format!("目录 {} 归属变化，等待重新同步", entry.file_id));
            }
            _ => {}
        }
    }
    if !missing.is_empty()
        && state
            .catalog_db
            .commit_changes(&missing, false)
            .map_err(|e| e.to_string())?
            .len()
            != missing.len()
    {
        return Err("目录祖先链变化，等待重新同步".into());
    }
    Ok(())
}

/// A folder event only enumerates its own subtree. Do not run the entire mapping or
/// prune files absent from a partial listing. Each child goes through normal ownership checks.
async fn include_subtree(
    state: &AppState,
    root: CloudEntry,
    skipped: &[String],
    changes: &mut Vec<EntryChange>,
) -> Result<(), String> {
    let mut seen = HashSet::new();
    let mut planned: HashSet<_> = changes.iter().map(|c| c.id().to_owned()).collect();
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        if !seen.insert(dir.file_id.clone()) || should_skip_path(&dir.path, skipped) {
            continue;
        }
        let children = state
            .driver
            .list(&dir.file_id)
            .await
            .map_err(|e| format!("读取生活事件子目录 {} 失败: {e}", dir.file_id))?;
        for obj in children {
            if !valid_segment(&obj.name)
                || obj.parent_id != dir.file_id
                || matches!(obj.id.as_str(), "" | "0")
            {
                continue;
            }
            let child = CloudEntry {
                file_id: obj.id,
                parent_id: dir.file_id.clone(),
                path: join_cloud_path(&dir.path, &obj.name),
                name: obj.name,
                is_dir: obj.is_dir,
                size: obj.size,
                sha1: obj.sha1,
                pick_code: obj.pick_code,
                updated_at: obj.updated_at,
            };
            if planned.insert(child.file_id.clone()) {
                let existing = state
                    .catalog_db
                    .get_by_id(&child.file_id)
                    .map_err(|e| e.to_string())?;
                match existing {
                    None => changes.push(EntryChange::Add(child.clone())),
                    Some(before)
                        if before.parent_id == dir.file_id && before.path == child.path =>
                    {
                        changes.push(EntryChange::Update {
                            before,
                            after: child.clone(),
                        });
                    }
                    Some(_) => continue,
                }
            }
            if child.is_dir {
                stack.push(child);
            }
        }
    }
    Ok(())
}
