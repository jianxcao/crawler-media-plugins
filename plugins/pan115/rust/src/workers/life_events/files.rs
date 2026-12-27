//! The durable intent contains the exact paths to refresh even if a restart finds
//! the write or unlink already complete. Paths are re-authorized on each attempt.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::ownership::{FileVersion, Owner, read_owner};
use crawler_process_plugin_sdk::{LibraryRefreshAction, LibraryRoots, PluginAction};
use serde::{Deserialize, Serialize};

use super::{AppState, Pan115Config, best_life_event_rule, normalized_jump_dirs};
use crate::config::{map_cloud_path_to_rel, resolve_mapping_output_dir};
use crate::store::CloudEntry;
use crate::store::catalog_db::{EntryChange, valid_segment};
use crate::workers::bulk_strm::{
    has_allowed_ext, replace_ext_with_strm, should_skip_path, write_strm_if_changed,
};
use crate::workers::{build_strm_url, ensure_within_allowed_dirs};

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Intent {
    entries: Vec<EntryChange>,
    files: HashMap<String, Targets>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Targets {
    write: Option<(PathBuf, Option<FileVersion>)>,
    remove: Option<(PathBuf, FileVersion)>,
}

pub(super) struct SyncContext<'a> {
    state: &'a AppState,
    cfg: &'a Pan115Config,
    roots: Vec<LibraryRoots>,
    allowed: Vec<PathBuf>,
    media_exts: HashSet<String>,
}

impl<'a> SyncContext<'a> {
    pub(super) async fn new(state: &'a AppState, cfg: &'a Pan115Config) -> Self {
        Self {
            state,
            cfg,
            roots: state.library_roots.read().await.clone(),
            allowed: state.allowed_writable_dirs(),
            media_exts: cfg
                .strm
                .media_exts
                .iter()
                .map(|s| s.trim_start_matches('.').to_ascii_lowercase())
                .collect(),
        }
    }

    fn target(&self, entry: &CloudEntry) -> Result<Option<PathBuf>, String> {
        if entry.is_dir
            || matches!(entry.pick_code.trim(), "" | "_path")
            || !has_allowed_ext(&entry.name, &self.media_exts)
        {
            return Ok(None);
        }
        let Some(rule) = best_life_event_rule(self.cfg, &entry.path) else {
            return Ok(None);
        };
        if should_skip_path(&entry.path, &normalized_jump_dirs(self.cfg, rule)) {
            return Ok(None);
        }
        let rel = map_cloud_path_to_rel(&entry.path, &rule.cloud_dir, rule.keep_cloud_prefix);
        if !rel.split('/').all(valid_segment) {
            return Ok(None);
        }
        let base = resolve_mapping_output_dir(rule, &self.roots)?;
        let safe_base = ensure_within_allowed_dirs(&base, &self.allowed)?;
        // A mapping may name a subdirectory of an allowed root. Canonicalizing
        // a symlink there could silently redirect a delete into a sibling mapping.
        if let Some((root, rel_base)) = self
            .allowed
            .iter()
            .find_map(|root| base.strip_prefix(root).ok().map(|rel| (root, rel)))
        {
            let canonical =
                std::fs::canonicalize(root).map_err(|e| format!("解析 STRM 根目录失败: {e}"))?;
            if canonical.join(rel_base) != safe_base {
                tracing::warn!(path = %base.display(), "跳过与配置路径不一致的 STRM 输出目录");
                return Ok(None);
            }
        }
        let mut candidate = safe_base.clone();
        for part in Path::new(&replace_ext_with_strm(&rel)) {
            candidate.push(part);
            match std::fs::symlink_metadata(&candidate) {
                Ok(meta) if meta.is_symlink() => {
                    tracing::warn!(path = %candidate.display(), "跳过含符号链接的 STRM 路径");
                    return Ok(None);
                }
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(format!("读取 STRM 路径 {} 失败: {e}", candidate.display())),
            }
        }
        let checked = ensure_within_allowed_dirs(&candidate, &self.allowed)?;
        if checked != candidate || !checked.starts_with(&safe_base) {
            return Ok(None);
        }
        Ok(Some(checked))
    }

    fn url(&self, entry: &CloudEntry) -> String {
        build_strm_url(
            &self.cfg.strm.public_base_url,
            &self.state.env.plugin_id,
            &self.cfg.strm.sign_secret,
            &entry.pick_code,
        )
    }

    async fn owner(&self, path: &Path, entry: &CloudEntry) -> Result<Owner, String> {
        read_owner(path, &entry.pick_code, &self.url(entry)).await
    }

    async fn targets(&self, change: &EntryChange) -> Result<Targets, String> {
        let mut targets = Targets::default();
        let mut next = None;
        if let Some(entry) = change.after() {
            next = self.target(entry)?;
            if let Some(path) = &next {
                match self.owner(path, entry).await? {
                    Owner::Other => return Ok(targets),
                    Owner::Same { current: true, .. } => {}
                    Owner::Same { version, .. } => {
                        targets.write = Some((path.clone(), Some(version)))
                    }
                    Owner::Missing => targets.write = Some((path.clone(), None)),
                }
            } else if best_life_event_rule(self.cfg, &entry.path).is_some() {
                // A blocked, aliased or skipped destination must not lead to unlinking the source.
                return Ok(targets);
            }
        }
        if let Some(entry) = change.before()
            && let Some(old) = self.target(entry)?
            && next.as_ref() != Some(&old)
            && let Owner::Same { version, .. } = self.owner(&old, entry).await?
        {
            targets.remove = Some((old, version));
        }
        Ok(targets)
    }

    pub(super) async fn prepare(&self, entries: Vec<EntryChange>) -> Result<Intent, String> {
        let mut files = HashMap::new();
        for change in &entries {
            let targets = self.targets(change).await?;
            if targets.write.is_some() || targets.remove.is_some() {
                files.insert(change.id().to_string(), targets);
            }
        }
        Ok(Intent { entries, files })
    }

    pub(super) async fn execute(
        &self,
        intent: &Intent,
        replay: bool,
        action_id: String,
    ) -> Result<Option<PluginAction>, String> {
        let confirmed = self
            .state
            .catalog_db
            .commit_changes(&intent.entries, replay)
            .map_err(|e| e.to_string())?;
        let mut changed = BTreeSet::new();
        for change in &intent.entries {
            let Some(targets) = intent.files.get(change.id()) else {
                continue;
            };
            if !confirmed.contains(change.id()) {
                continue;
            }
            if let (Some((path, version)), Some(entry)) = (&targets.write, change.after()) {
                if !self.write(path, version.as_ref(), entry, change).await? {
                    continue;
                }
                changed.insert(path.to_string_lossy().into_owned());
            }
            if let (Some((path, version)), Some(entry)) = (&targets.remove, change.before()) {
                if !self.destination_ready(change).await?
                    || self.target(entry)?.as_deref() != Some(path)
                {
                    continue;
                }
                match self.owner(path, entry).await? {
                    Owner::Same {
                        version: current, ..
                    } if &current == version && self.current(change)? => {
                        match tokio::fs::remove_file(path).await {
                            Ok(()) => {}
                            Err(e) if e.kind() == ErrorKind::NotFound => {}
                            Err(e) => {
                                return Err(format!("删除 STRM 文件 {} 失败: {e}", path.display()));
                            }
                        }
                    }
                    Owner::Missing if replay && self.current(change)? => {}
                    _ => continue,
                }
                changed.insert(path.to_string_lossy().into_owned());
            }
        }
        Ok((!changed.is_empty()).then(|| {
            PluginAction::LibraryRefresh(LibraryRefreshAction {
                action_id,
                library_id: None,
                root_id: None,
                relative_paths: Vec::new(),
                paths: changed.into_iter().collect(),
            })
        }))
    }

    fn current(&self, change: &EntryChange) -> Result<bool, String> {
        self.state
            .catalog_db
            .change_still_current(change)
            .map_err(|e| e.to_string())
    }

    async fn destination_ready(&self, change: &EntryChange) -> Result<bool, String> {
        let Some(entry) = change.after() else {
            return Ok(true);
        };
        if best_life_event_rule(self.cfg, &entry.path).is_none() {
            return Ok(true);
        }
        let Some(path) = self.target(entry)? else {
            return Ok(false);
        };
        Ok(matches!(
            self.owner(&path, entry).await?,
            Owner::Same { current: true, .. }
        ))
    }

    async fn write(
        &self,
        path: &Path,
        expected: Option<&FileVersion>,
        entry: &CloudEntry,
        change: &EntryChange,
    ) -> Result<bool, String> {
        if self.target(entry)?.as_deref() != Some(path) || !self.current(change)? {
            return Ok(false);
        }
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("创建 STRM 目录 {} 失败: {e}", parent.display()))?;
        }
        if self.target(entry)?.as_deref() != Some(path) {
            return Ok(false);
        }
        match self.owner(path, entry).await? {
            Owner::Same { current: true, .. } => return self.current(change),
            Owner::Same { version, .. } if Some(&version) == expected => {}
            Owner::Missing if expected.is_none() => {}
            _ => return Ok(false),
        }
        if !self.current(change)? {
            return Ok(false);
        }
        write_strm_if_changed(path, &self.url(entry)).await?;
        Ok(true)
    }
}
