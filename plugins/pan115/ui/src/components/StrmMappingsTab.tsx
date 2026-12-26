import { useEffect, useRef, useState } from "react";
import type { PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

import {
  type OverviewResponse,
  type StrmMappingRule,
  type StrmSyncMode,
  type StrmTaskRecord,
  fetchStrmTasks,
  formatTs,
  previewMappedPath,
  runStrmMapping,
  strmModeHint,
  strmModeLabel,
  updateConfig,
} from "../api";
import {
  ChevronRightIcon,
  EditIcon,
  FolderIcon,
  PlayIcon,
  PlusIcon,
  RefreshIcon,
  RouteIcon,
  TrashIcon,
} from "../icons";
import { CloudFolderPickerModal } from "./CloudFolderPickerModal";
import { Modal } from "./Modal";
import { Tooltip } from "./Tooltip";

interface StrmMappingsTabProps {
  host: PluginHostSDK;
  overview: OverviewResponse | null;
  draftFromCloud: { cid: string; cloudDir: string } | null;
  onDraftConsumed: () => void;
  onChanged: () => Promise<void>;
  onError: (msg: string | null) => void;
  onMessage: (msg: string | null) => void;
}

type TargetMode = "library" | "custom";

function makeEmptyRule(
  overview: OverviewResponse | null,
  cid = "0",
  cloudDir = "/test",
): StrmMappingRule {
  const firstLib = overview?.library_roots[0];
  const firstRoot = firstLib?.roots[0];
  return {
    id: `map-${Date.now()}`,
    name: cloudDir.split("/").filter(Boolean).pop() || "新建映射",
    enabled: true,
    cloud_cid: cid,
    cloud_dir: cloudDir,
    library_id: firstLib?.library_id ?? "",
    root_id: firstRoot?.root_id ?? "",
    target_subdir: "",
    output_dir: firstLib ? "" : overview?.writable_dirs[0] ?? "",
    keep_cloud_prefix: false,
    mode: "fast",
    jump_dirs: [],
    download_subtitles: false,
    skip_existing_strm: true,
    prune_stale: false,
    schedule_enabled: false,
    interval_minutes: 120,
    life_event_sync: true,
  };
}

function resolveRuleTargetDisplay(rule: StrmMappingRule, overview: OverviewResponse | null): string {
  if (rule.output_dir.trim()) {
    return rule.output_dir.trim();
  }
  const lib = overview?.library_roots.find((l) => l.library_id === rule.library_id);
  const root = lib?.roots.find((r) => r.root_id === rule.root_id) ?? lib?.roots[0];
  const base = root?.path || lib?.name || rule.library_id || "未指定目标";
  const sub = rule.target_subdir.trim().replace(/^\/+|\/+$/g, "");
  return sub ? `${base.replace(/\/+$/, "")}/${sub}` : base;
}

export function StrmMappingsTab({
  host,
  overview,
  draftFromCloud,
  onDraftConsumed,
  onChanged,
  onError,
  onMessage,
}: StrmMappingsTabProps) {
  const [tasks, setTasks] = useState<StrmTaskRecord[]>([]);
  const [loadingTasks, setLoadingTasks] = useState(false);
  const [runningId, setRunningId] = useState<string | null>(null);
  const trackedRunningIdsRef = useRef<Set<string>>(new Set());

  const [modalOpen, setModalOpen] = useState(false);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [editingIndex, setEditingIndex] = useState<number | null>(null);
  const [draft, setDraft] = useState<StrmMappingRule>(() => makeEmptyRule(overview));
  const [targetMode, setTargetMode] = useState<TargetMode>("custom");
  const [jumpDirsText, setJumpDirsText] = useState("");
  const [saving, setSaving] = useState(false);
  const [deleteConfirm, setDeleteConfirm] = useState<StrmMappingRule | null>(null);

  const rules = overview?.config.strm_mappings ?? [];
  const hasLibraries = (overview?.library_roots.length ?? 0) > 0;

  const loadTasks = async () => {
    setLoadingTasks(true);
    try {
      const res = await fetchStrmTasks(host);
      setTasks(res.items);
    } catch {
      // silent secondary refresh
    } finally {
      setLoadingTasks(false);
    }
  };

  useEffect(() => {
    void loadTasks();
  }, [host]); // eslint-disable-line react-hooks/exhaustive-deps

  const hasRunningTask = tasks.some((t) => t.status === "running");
  useEffect(() => {
    if (!hasRunningTask) return;
    const timer = window.setInterval(async () => {
      try {
        const res = await fetchStrmTasks(host);
        setTasks(res.items);
        const stillRunning = new Set(res.items.filter((t) => t.status === "running").map((t) => t.id));
        let finishedAny = false;
        for (const id of Array.from(trackedRunningIdsRef.current)) {
          if (!stillRunning.has(id)) {
            trackedRunningIdsRef.current.delete(id);
            finishedAny = true;
            const done = res.items.find((t) => t.id === id);
            if (done?.status === "completed") {
              onMessage(
                `同步完成：共扫描 ${done.total_files} 个媒体文件，写入 ${done.written_files}，清理 ${done.deleted_files}`,
              );
            } else if (done?.status === "failed") {
              onError(done.error || "STRM 后台同步任务失败");
            }
          }
        }
        if (finishedAny) {
          await onChanged();
        }
      } catch {
        // silent poll retry
      }
    }, 2500);
    return () => window.clearInterval(timer);
  }, [hasRunningTask, host, onChanged, onError, onMessage]);

  const openEditor = (rule: StrmMappingRule, idx: number | null) => {
    setEditingIndex(idx);
    setDraft({ ...rule });
    setTargetMode(hasLibraries && rule.library_id && !rule.output_dir ? "library" : hasLibraries && !rule.output_dir ? "library" : "custom");
    setJumpDirsText((rule.jump_dirs ?? []).join(", "));
    setModalOpen(true);
  };

  useEffect(() => {
    if (draftFromCloud) {
      openEditor(makeEmptyRule(overview, draftFromCloud.cid, draftFromCloud.cloudDir), null);
      onDraftConsumed();
    }
  }, [draftFromCloud]); // eslint-disable-line react-hooks/exhaustive-deps

  const saveRule = async () => {
    if (!draft.cloud_dir.trim()) {
      onError("请填写或选择云盘源目录");
      return;
    }
    const cleanRule: StrmMappingRule = {
      ...draft,
      name: draft.name.trim() || draft.cloud_dir.trim(),
      cloud_cid: draft.cloud_cid.trim() || "0",
      cloud_dir: draft.cloud_dir.trim().startsWith("/")
        ? draft.cloud_dir.trim()
        : `/${draft.cloud_dir.trim()}`,
      library_id: targetMode === "library" && hasLibraries ? draft.library_id : "",
      root_id: targetMode === "library" && hasLibraries ? draft.root_id : "",
      target_subdir: targetMode === "library" && hasLibraries ? draft.target_subdir.trim() : "",
      output_dir: targetMode === "custom" || !hasLibraries ? draft.output_dir.trim() : "",
      interval_minutes: Math.max(15, Number(draft.interval_minutes) || 120),
      jump_dirs: jumpDirsText
        .split(/[,\n]/)
        .map((s) => s.trim())
        .filter(Boolean),
    };
    if ((targetMode === "custom" || !hasLibraries) && !cleanRule.output_dir) {
      onError("请填写本地输出目录路径");
      return;
    }
    if (targetMode === "library" && hasLibraries && !cleanRule.library_id) {
      onError("请选择目标媒体库");
      return;
    }

    setSaving(true);
    onError(null);
    onMessage(null);
    try {
      const nextRules =
        editingIndex === null
          ? [...rules, cleanRule]
          : rules.map((r, i) => (i === editingIndex ? cleanRule : r));
      await updateConfig(host, { strm_mappings: nextRules });
      setModalOpen(false);
      onMessage(editingIndex === null ? "已新增 STRM 映射规则" : "已更新 STRM 映射规则");
      await onChanged();
    } catch (err) {
      onError((err as Error).message || "保存 STRM 映射规则失败");
    } finally {
      setSaving(false);
    }
  };

  const confirmDelete = async () => {
    if (!deleteConfirm) return;
    setSaving(true);
    onError(null);
    try {
      const nextRules = rules.filter((r) => r.id !== deleteConfirm.id);
      await updateConfig(host, { strm_mappings: nextRules });
      setDeleteConfirm(null);
      onMessage(`已删除规则「${deleteConfirm.name}」`);
      await onChanged();
    } catch (err) {
      onError((err as Error).message || "删除映射规则失败");
    } finally {
      setSaving(false);
    }
  };

  const runRuleNow = async (rule: StrmMappingRule, mode?: StrmSyncMode) => {
    setRunningId(rule.id);
    onError(null);
    onMessage(null);
    try {
      const task = await runStrmMapping(host, rule.id, mode);
      if (task.status === "running") {
        trackedRunningIdsRef.current.add(task.id);
        onMessage(
          `已启动「${rule.name}」后台同步任务，正在实时同步进度（可前往「运行日志」查看详情）`,
        );
      } else if (task.status === "completed") {
        onMessage(
          `同步完成：共扫描 ${task.total_files} 个媒体文件，写入 ${task.written_files}，清理 ${task.deleted_files}`,
        );
      }
      await loadTasks();
    } catch (err) {
      onError((err as Error).message || "执行 STRM 同步失败");
    } finally {
      setRunningId(null);
    }
  };

  const targetBasePreview =
    targetMode === "custom" || !hasLibraries
      ? draft.output_dir || "/tmp/strm/test"
      : resolveRuleTargetDisplay(
          { ...draft, output_dir: "", library_id: draft.library_id, root_id: draft.root_id },
          overview,
        );

  const selectedLib = overview?.library_roots.find((l) => l.library_id === draft.library_id);

  return (
    <div className="cm-p115-stack">
      <section className="cm-p115-panel">
        <div className="cm-p115-panel__head">
          <div>
            <h3 className="cm-p115-panel__title">
              <RouteIcon />
              STRM 目录映射规则
            </h3>
            <p className="cm-p115-panel__desc">
              统一管理云盘目录 → 本地输出目录映射、前缀剥离、定时同步与生活事件增量同步。
            </p>
          </div>
          <div className="cm-p115-row">
            <Tooltip content="刷新 STRM 同步任务历史">
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm"
                onClick={() => void loadTasks()}
              >
                <RefreshIcon width={14} height={14} />
                刷新任务
              </button>
            </Tooltip>
            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--sm cm-p115-btn--primary"
              onClick={() => openEditor(makeEmptyRule(overview), null)}
            >
              <PlusIcon width={14} height={14} />
              新增映射
            </button>
          </div>
        </div>

        {rules.length === 0 ? (
          <div className="cm-p115-empty">
            <RouteIcon width={28} height={28} />
            <div>还没有 STRM 映射规则。</div>
            <span className="cm-p115-muted">
              例如将云盘 <code className="cm-p115-mono">/test</code> 映射到{" "}
              <code className="cm-p115-mono">/tmp/strm/test</code>，默认剥离云盘前缀。
            </span>
          </div>
        ) : (
          <div className="cm-p115-stack-sm">
            {rules.map((rule, idx) => {
              const target = resolveRuleTargetDisplay(rule, overview);
              return (
                <div key={rule.id} className="cm-p115-rule-card">
                  <div className="cm-p115-between">
                    <div className="cm-p115-row">
                      <span className="cm-p115-dot" data-tone={rule.enabled ? "ok" : undefined} />
                      <strong style={{ fontSize: 14 }}>{rule.name}</strong>
                      <span className="cm-p115-pill" data-tone={rule.mode === "fast" || rule.mode === "tree" ? "info" : undefined}>
                        {strmModeLabel(rule.mode)}
                      </span>
                      {rule.keep_cloud_prefix ? (
                        <span className="cm-p115-pill">保留云盘前缀</span>
                      ) : (
                        <span className="cm-p115-pill" data-tone="info">
                          剥离前缀
                        </span>
                      )}
                      {rule.schedule_enabled ? (
                        <span className="cm-p115-pill">每 {rule.interval_minutes} 分钟</span>
                      ) : null}
                      {rule.life_event_sync ? <span className="cm-p115-pill">事件同步</span> : null}
                    </div>
                    <div className="cm-p115-row">
                      <button
                        type="button"
                        className="cm-p115-btn cm-p115-btn--sm cm-p115-btn--primary"
                        disabled={runningId !== null}
                        onClick={() => void runRuleNow(rule)}
                      >
                        <PlayIcon width={13} height={13} />
                        {runningId === rule.id ? "同步中..." : "立即同步"}
                      </button>
                      <Tooltip content="编辑映射规则">
                        <button
                          type="button"
                          className="cm-p115-icon-btn"
                          aria-label={`编辑规则 ${rule.name}`}
                          onClick={() => openEditor(rule, idx)}
                        >
                          <EditIcon width={15} height={15} />
                        </button>
                      </Tooltip>
                      <Tooltip content="删除映射规则">
                        <button
                          type="button"
                          className="cm-p115-icon-btn cm-p115-icon-btn--danger"
                          aria-label={`删除规则 ${rule.name}`}
                          onClick={() => setDeleteConfirm(rule)}
                        >
                          <TrashIcon width={15} height={15} />
                        </button>
                      </Tooltip>
                    </div>
                  </div>
                  <div className="cm-p115-rule-route">
                    <span className="cm-p115-path-chip">{rule.cloud_dir}</span>
                    <ChevronRightIcon width={14} height={14} className="cm-p115-faint" />
                    <span className="cm-p115-path-chip">{target}</span>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </section>

      <section className="cm-p115-panel">
        <div className="cm-p115-panel__head">
          <h3 className="cm-p115-panel__title">最近 STRM 同步记录</h3>
          <span className="cm-p115-pill">{loadingTasks ? "刷新中..." : `${tasks.length} 条`}</span>
        </div>
        <div className="cm-p115-table-wrap">
          <table className="cm-p115-table">
            <thead>
              <tr>
                <th>状态</th>
                <th>模式</th>
                <th>云盘目录 → 输出目录</th>
                <th>扫描 / 写入 / 删除</th>
                <th>时间</th>
              </tr>
            </thead>
            <tbody>
              {tasks.length === 0 ? (
                <tr>
                  <td colSpan={5}>
                    <div className="cm-p115-empty">暂无同步任务记录。</div>
                  </td>
                </tr>
              ) : (
                tasks.map((t) => (
                  <tr key={t.id}>
                    <td>
                      <span
                        className="cm-p115-pill"
                        data-tone={
                          t.status === "completed" || t.status === "succeeded"
                            ? "ok"
                            : t.status === "failed"
                              ? "danger"
                              : "info"
                        }
                      >
                        {t.status}
                      </span>
                    </td>
                    <td className="cm-p115-muted">{strmModeLabel(t.mode)}</td>
                    <td className="cm-p115-mono">
                      {t.cloud_dir} → {t.output_dir}
                      {t.error ? (
                        <div style={{ color: "var(--danger)", fontSize: 11 }}>{t.error}</div>
                      ) : null}
                    </td>
                    <td className="cm-p115-mono">
                      {t.total_files} / {t.written_files} / {t.deleted_files}
                    </td>
                    <td className="cm-p115-mono cm-p115-muted">{formatTs(t.updated_at)}</td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>
      </section>

      <Modal
        open={modalOpen}
        wide
        title={editingIndex === null ? "新增 STRM 映射规则" : "编辑 STRM 映射规则"}
        description="默认剥离云盘源目录前缀，直接将相对结构生成到目标路径下。"
        onClose={() => setModalOpen(false)}
        footer={
          <>
            <button type="button" className="cm-p115-btn" onClick={() => setModalOpen(false)}>
              取消
            </button>
            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--primary"
              disabled={saving}
              onClick={() => void saveRule()}
            >
              {saving ? "保存中..." : "保存规则"}
            </button>
          </>
        }
      >
        <div className="cm-p115-two-col">
          <label className="cm-p115-field">
            <span className="cm-p115-field__label">规则名称</span>
            <input
              className="cm-p115-input"
              value={draft.name}
              onChange={(e) => setDraft((d) => ({ ...d, name: e.target.value }))}
              placeholder="例如 测试目录"
            />
          </label>
          <label className="cm-p115-field">
            <span className="cm-p115-field__label">同步模式</span>
            <select
              className="cm-p115-select"
              value={draft.mode}
              onChange={(e) => setDraft((d) => ({ ...d, mode: e.target.value as StrmSyncMode }))}
            >
              <option value="fast">超快速迭代（全量目录 + 全量文件 · 推荐）</option>
              <option value="tree">目录树导出（Cookie UTF-16 目录树）</option>
              <option value="cache">目录树逐层迭代（缓存优先）</option>
              <option value="api">目录树逐层迭代（强制实时）</option>
              <option value="db">仅本地缓存（零 API）</option>
            </select>
            <span className="cm-p115-field__hint">{strmModeHint(draft.mode)}</span>
          </label>
        </div>

        <label className="cm-p115-field">
          <span className="cm-p115-field__label">云盘源目录</span>
          <div className="cm-p115-row" style={{ flexWrap: "nowrap" }}>
            <input
              className="cm-p115-input cm-p115-mono"
              value={draft.cloud_dir}
              onChange={(e) => setDraft((d) => ({ ...d, cloud_dir: e.target.value }))}
              placeholder="/test"
            />
            <button
              type="button"
              className="cm-p115-btn"
              onClick={() => setPickerOpen(true)}
            >
              <FolderIcon width={14} height={14} />
              选择目录
            </button>
          </div>
          <span className="cm-p115-field__hint cm-p115-mono">
            当前已绑定 CID：{draft.cloud_cid || "0"}（选择目录会自动填充）
          </span>
        </label>

        <div className="cm-p115-stack-sm">
          {hasLibraries ? (
            <div className="cm-p115-between">
              <span className="cm-p115-field__label">输出目标</span>
              <div className="cm-p115-seg">
                <button
                  type="button"
                  className="cm-p115-seg__item"
                  data-active={targetMode === "library" ? "true" : "false"}
                  onClick={() => setTargetMode("library")}
                >
                  关联媒体库
                </button>
                <button
                  type="button"
                  className="cm-p115-seg__item"
                  data-active={targetMode === "custom" ? "true" : "false"}
                  onClick={() => setTargetMode("custom")}
                >
                  自定义本地目录
                </button>
              </div>
            </div>
          ) : null}

          {hasLibraries && targetMode === "library" ? (
            <div className="cm-p115-two-col">
              <label className="cm-p115-field">
                <span className="cm-p115-field__label">媒体库（自动同步自宿主）</span>
                <select
                  className="cm-p115-select"
                  value={draft.library_id}
                  onChange={(e) => {
                    const lib = overview?.library_roots.find((l) => l.library_id === e.target.value);
                    setDraft((d) => ({
                      ...d,
                      library_id: e.target.value,
                      root_id: lib?.roots[0]?.root_id ?? "",
                    }));
                  }}
                >
                  {(overview?.library_roots ?? []).map((lib) => (
                    <option key={lib.library_id} value={lib.library_id}>
                      {lib.name}
                    </option>
                  ))}
                </select>
              </label>
              <label className="cm-p115-field">
                <span className="cm-p115-field__label">根目录</span>
                <select
                  className="cm-p115-select"
                  value={draft.root_id}
                  onChange={(e) => setDraft((d) => ({ ...d, root_id: e.target.value }))}
                >
                  {(selectedLib?.roots ?? []).map((r) => (
                    <option key={r.root_id} value={r.root_id}>
                      {r.path}
                    </option>
                  ))}
                </select>
              </label>
              <label className="cm-p115-field">
                <span className="cm-p115-field__label">可选子目录</span>
                <input
                  className="cm-p115-input cm-p115-mono"
                  value={draft.target_subdir}
                  onChange={(e) => setDraft((d) => ({ ...d, target_subdir: e.target.value }))}
                  placeholder="留空则直接写入根目录"
                />
              </label>
            </div>
          ) : (
            <label className="cm-p115-field">
              <span className="cm-p115-field__label">本地输出目录</span>
              <input
                className="cm-p115-input cm-p115-mono"
                value={draft.output_dir}
                onChange={(e) => setDraft((d) => ({ ...d, output_dir: e.target.value }))}
                placeholder={overview?.writable_dirs[0] ?? "/tmp/strm/test"}
              />
              {overview && overview.writable_dirs.length > 0 ? (
                <span className="cm-p115-field__hint">
                  可写目录：{overview.writable_dirs.join("、")}（生成到宿主媒体库目录下的 .strm 会自动触发精准入库，无需绑定库 ID）
                </span>
              ) : (
                <span className="cm-p115-field__hint">
                  生成到宿主媒体库目录下的 .strm 会自动触发精准入库，无需绑定库 ID。
                </span>
              )}
            </label>
          )}
        </div>

        <div className="cm-p115-preview">
          <div className="cm-p115-between">
            <span className="cm-p115-faint">生成路径实时预览</span>
            <label className="cm-p115-check" style={{ fontSize: 12 }}>
              <input
                type="checkbox"
                checked={draft.keep_cloud_prefix}
                onChange={(e) => setDraft((d) => ({ ...d, keep_cloud_prefix: e.target.checked }))}
              />
              <span>保留云盘目录前缀</span>
            </label>
          </div>
          <span className="cm-p115-mono">{draft.cloud_dir || "/test"}/电影示例/Demo.mkv</span>
          <span className="cm-p115-mono" style={{ color: "var(--ok)" }}>
            →{" "}
            {previewMappedPath(
              draft.cloud_dir || "/test",
              targetBasePreview,
              draft.keep_cloud_prefix,
            )}
          </span>
        </div>

        <div className="cm-p115-two-col">
          <label className="cm-p115-field">
            <span className="cm-p115-field__label">排除目录（逗号或换行分隔）</span>
            <input
              className="cm-p115-input"
              value={jumpDirsText}
              onChange={(e) => setJumpDirsText(e.target.value)}
              placeholder="temp, trailers, sample"
            />
          </label>
          <label className="cm-p115-field">
            <span className="cm-p115-field__label">定时间隔（分钟，≥15）</span>
            <input
              className="cm-p115-input cm-p115-mono"
              type="number"
              min={15}
              value={draft.interval_minutes}
              disabled={!draft.schedule_enabled}
              onChange={(e) =>
                setDraft((d) => ({ ...d, interval_minutes: Number(e.target.value) || 120 }))
              }
            />
          </label>
        </div>

        <div className="cm-p115-row" style={{ gap: 16 }}>
          <label className="cm-p115-check">
            <input
              type="checkbox"
              checked={draft.enabled}
              onChange={(e) => setDraft((d) => ({ ...d, enabled: e.target.checked }))}
            />
            <span>启用规则</span>
          </label>
          <label className="cm-p115-check">
            <input
              type="checkbox"
              checked={draft.skip_existing_strm}
              onChange={(e) => setDraft((d) => ({ ...d, skip_existing_strm: e.target.checked }))}
            />
            <span>跳过已有 STRM</span>
          </label>
          <label className="cm-p115-check">
            <input
              type="checkbox"
              checked={draft.download_subtitles}
              onChange={(e) => setDraft((d) => ({ ...d, download_subtitles: e.target.checked }))}
            />
            <span>下载同名字幕</span>
          </label>
          <label className="cm-p115-check">
            <input
              type="checkbox"
              checked={draft.prune_stale}
              onChange={(e) => setDraft((d) => ({ ...d, prune_stale: e.target.checked }))}
            />
            <span>清理过期 STRM</span>
          </label>
          <label className="cm-p115-check">
            <input
              type="checkbox"
              checked={draft.schedule_enabled}
              onChange={(e) => setDraft((d) => ({ ...d, schedule_enabled: e.target.checked }))}
            />
            <span>定时同步</span>
          </label>
          <label className="cm-p115-check">
            <input
              type="checkbox"
              checked={draft.life_event_sync}
              onChange={(e) => setDraft((d) => ({ ...d, life_event_sync: e.target.checked }))}
            />
            <span>生活事件触发</span>
          </label>
        </div>
      </Modal>

      <CloudFolderPickerModal
        open={pickerOpen}
        host={host}
        title="选择云盘源目录"
        confirmLabel="使用此目录"
        onClose={() => setPickerOpen(false)}
        onConfirm={(target) => {
          setDraft((d) => ({
            ...d,
            cloud_cid: target.cid,
            cloud_dir: target.path,
            name: d.name.trim() && d.name !== "新建映射" ? d.name : target.path.split("/").filter(Boolean).pop() || "根目录",
          }));
          setPickerOpen(false);
        }}
      />

      <Modal
        open={deleteConfirm !== null}
        title="删除映射规则"
        description={`确认删除规则「${deleteConfirm?.name ?? ""}」？已生成的 .strm 文件不会被删除。`}
        onClose={() => setDeleteConfirm(null)}
        footer={
          <>
            <button type="button" className="cm-p115-btn" onClick={() => setDeleteConfirm(null)}>
              取消
            </button>
            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--danger-solid"
              disabled={saving}
              onClick={() => void confirmDelete()}
            >
              确认删除
            </button>
          </>
        }
      >
        <div className="cm-p115-path-chip">{deleteConfirm?.cloud_dir}</div>
      </Modal>
    </div>
  );
}
