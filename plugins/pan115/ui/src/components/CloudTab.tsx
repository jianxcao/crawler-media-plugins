import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import type { PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

import {
  type CloudEntry,
  type OverviewResponse,
  type PlayUrlResponse,
  clearLinkCache,
  copyCloud,
  copyToClipboard,
  createCloudDir,
  deleteCloud,
  fetchPlayUrl,
  formatBytes,
  formatTs,
  invalidateCloudCache,
  isMediaFile,
  listCloud,
  moveCloud,
  renameCloud,
  searchCloud,
} from "../api";
import {
  ChevronRightIcon,
  CopyIcon,
  EditIcon,
  FileIcon,
  FilmIcon,
  FolderIcon,
  LinkIcon,
  MoveIcon,
  PlayIcon,
  PlusIcon,
  RefreshIcon,
  RouteIcon,
  SearchIcon,
  TrashIcon,
} from "../icons";
import { CloudFolderPickerModal } from "./CloudFolderPickerModal";
import { Modal } from "./Modal";
import { Tooltip } from "./Tooltip";

interface CloudTabProps {
  host: PluginHostSDK;
  overview: OverviewResponse | null;
  onCreateMappingFromDir: (cid: string, cloudDir: string) => void;
  onError: (msg: string | null) => void;
  onMessage: (msg: string | null) => void;
}

type DialogState =
  | { kind: "mkdir" }
  | { kind: "rename"; entry: CloudEntry }
  | { kind: "delete"; entries: CloudEntry[] }
  | null;

type PickerState = {
  mode: "move" | "copy";
  entries: CloudEntry[];
} | null;

export function CloudTab({
  host,
  overview,
  onCreateMappingFromDir,
  onError,
  onMessage,
}: CloudTabProps) {
  const [crumbs, setCrumbs] = useState<Array<{ cid: string; name: string; path: string }>>([
    { cid: "0", name: "根目录", path: "/" },
  ]);
  const [items, setItems] = useState<CloudEntry[]>([]);
  const [source, setSource] = useState<"cache" | "remote" | "db">("cache");
  const [syncedAt, setSyncedAt] = useState(0);
  const [loading, setLoading] = useState(false);

  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());

  const [searchText, setSearchText] = useState("");
  const [searching, setSearching] = useState(false);
  const [searchResults, setSearchResults] = useState<CloudEntry[] | null>(null);

  const [playInfo, setPlayInfo] = useState<{ name: string; data: PlayUrlResponse } | null>(null);
  const [dialog, setDialog] = useState<DialogState>(null);
  const [dialogValue, setDialogValue] = useState("");
  const [dialogBusy, setDialogBusy] = useState(false);
  const [picker, setPicker] = useState<PickerState>(null);

  const scrollRef = useRef<HTMLDivElement | null>(null);
  const current = crumbs[crumbs.length - 1];

  const loadDir = useCallback(
    async (cid: string, path: string, force = false) => {
      setLoading(true);
      onError(null);
      try {
        const res = await listCloud(host, cid, path, { force });
        setItems(res.items);
        setSource(res.source);
        setSyncedAt(res.synced_at);
        setSearchResults(null);
        setSelectedIds(new Set());
        if (scrollRef.current) {
          scrollRef.current.scrollTop = 0;
        }
      } catch (err) {
        onError((err as Error).message || "读取云盘目录失败");
      } finally {
        setLoading(false);
      }
    },
    [host, onError],
  );

  useEffect(() => {
    if (overview?.capabilities.can_browse) {
      void loadDir(current.cid, current.path, false);
    }
  }, [overview?.capabilities.can_browse, current.cid, current.path, loadDir]);

  const displayItems = searchResults ?? items;
  const mediaExts = overview?.config.strm.media_exts;

  const selectedEntries = useMemo(
    () => displayItems.filter((it) => selectedIds.has(it.file_id)),
    [displayItems, selectedIds],
  );

  const allSelected = displayItems.length > 0 && selectedEntries.length === displayItems.length;

  const rowVirtualizer = useVirtualizer({
    count: displayItems.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 46,
    overscan: 12,
    getItemKey: (index) => displayItems[index]?.file_id ?? index,
  });

  const enterDir = (entry: CloudEntry) => {
    const nextPath =
      entry.path || (current.path === "/" ? `/${entry.name}` : `${current.path}/${entry.name}`);
    setCrumbs((prev) => [...prev, { cid: entry.file_id, name: entry.name, path: nextPath }]);
  };

  const jumpToCrumb = (idx: number) => {
    setCrumbs((prev) => prev.slice(0, idx + 1));
    setSearchResults(null);
    setSelectedIds(new Set());
  };

  const handleSearch = async () => {
    const q = searchText.trim();
    if (!q) {
      setSearchResults(null);
      return;
    }
    setSearching(true);
    onError(null);
    try {
      const res = await searchCloud(host, q, 200);
      setSearchResults(res.items);
      setSelectedIds(new Set());
    } catch (err) {
      onError((err as Error).message || "搜索本地缓存失败");
    } finally {
      setSearching(false);
    }
  };

  const handlePlayUrl = async (entry: CloudEntry) => {
    if (!entry.pick_code) {
      onError("该文件缺少 pick_code，无法解析播放地址");
      return;
    }
    onError(null);
    try {
      const data = await fetchPlayUrl(host, entry.pick_code);
      setPlayInfo({ name: entry.name, data });
    } catch (err) {
      onError((err as Error).message || "获取播放链接失败");
    }
  };

  const copyText = async (text: string, label: string) => {
    const ok = await copyToClipboard(text);
    onMessage(ok ? `已复制${label}` : `请手动复制：${text}`);
  };

  const toggleSelectOne = (fileId: string, checked: boolean) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (checked) next.add(fileId);
      else next.delete(fileId);
      return next;
    });
  };

  const toggleSelectAll = (checked: boolean) => {
    if (checked) {
      setSelectedIds(new Set(displayItems.map((it) => it.file_id)));
    } else {
      setSelectedIds(new Set());
    }
  };

  const openDialog = (next: DialogState, initial = "") => {
    setDialog(next);
    setDialogValue(initial);
  };

  const submitDialog = async () => {
    if (!dialog) return;
    setDialogBusy(true);
    onError(null);
    onMessage(null);
    try {
      if (dialog.kind === "mkdir") {
        const name = dialogValue.trim();
        if (!name) return;
        const full = current.path === "/" ? `/${name}` : `${current.path}/${name}`;
        await createCloudDir(host, full, current.cid);
        onMessage(`已创建目录 ${name}`);
      } else if (dialog.kind === "rename") {
        const name = dialogValue.trim();
        if (!name) return;
        await renameCloud(host, dialog.entry.file_id, name);
        onMessage(`已重命名为 ${name}`);
      } else if (dialog.kind === "delete") {
        const ids = dialog.entries.map((e) => e.file_id);
        await deleteCloud(host, ids, current.cid);
        onMessage(
          dialog.entries.length === 1
            ? `已删除 ${dialog.entries[0].name}`
            : `已删除 ${dialog.entries.length} 项`,
        );
      }
      setDialog(null);
      await loadDir(current.cid, current.path, true);
    } catch (err) {
      onError((err as Error).message || "操作失败");
    } finally {
      setDialogBusy(false);
    }
  };

  const handlePickerConfirm = async (target: { cid: string; path: string; name: string }) => {
    if (!picker) return;
    const ids = picker.entries.map((e) => e.file_id);
    if (picker.mode === "move") {
      await moveCloud(host, ids, target.cid, current.cid);
      onMessage(`已将 ${ids.length} 项移动到 ${target.path}`);
    } else {
      await copyCloud(host, ids, target.cid);
      onMessage(`已将 ${ids.length} 项复制到 ${target.path}`);
    }
    setPicker(null);
    setSelectedIds(new Set());
    await loadDir(current.cid, current.path, picker.mode === "move");
  };

  if (!overview?.capabilities.can_browse) {
    return (
      <section className="cm-p115-panel">
        <div className="cm-p115-empty">
          <FolderIcon width={28} height={28} />
          <div>请先在「账号与授权」标签页完成 Cookie 或 Open API 登录，即可浏览与管理 115 云盘文件。</div>
        </div>
      </section>
    );
  }

  return (
    <div className="cm-p115-stack">
      <section className="cm-p115-panel">
        <div className="cm-p115-between">
          <nav className="cm-p115-crumbs" aria-label="目录路径">
            {crumbs.map((c, idx) => (
              <span key={c.cid} className="cm-p115-row" style={{ gap: 2 }}>
                {idx > 0 ? <ChevronRightIcon className="cm-p115-faint" width={14} height={14} /> : null}
                <button
                  type="button"
                  className="cm-p115-crumb"
                  data-current={idx === crumbs.length - 1 ? "true" : "false"}
                  onClick={() => jumpToCrumb(idx)}
                >
                  {c.name}
                </button>
              </span>
            ))}
          </nav>

          <div className="cm-p115-row">
            <Tooltip content={syncedAt > 0 ? `上次同步：${formatTs(syncedAt)}` : "本地目录缓存优先"}>
              <span className="cm-p115-pill" data-tone={source === "remote" ? "info" : "ok"}>
                <span className="cm-p115-dot" data-tone={source === "remote" ? "info" : "ok"} />
                {source === "remote" ? "远端实时" : "本地缓存"}
                {syncedAt > 0 ? ` · ${formatTs(syncedAt)}` : ""}
              </span>
            </Tooltip>
            <span className="cm-p115-pill">{displayItems.length} 项</span>
          </div>
        </div>

        <div className="cm-p115-between">
          <form
            className="cm-p115-search-form"
            onSubmit={(e) => {
              e.preventDefault();
              void handleSearch();
            }}
          >
            <div className="cm-p115-search-wrap">
              <SearchIcon width={14} height={14} />
              <input
                className="cm-p115-input"
                value={searchText}
                onChange={(e) => setSearchText(e.target.value)}
                placeholder="搜索本地目录缓存..."
              />
            </div>
            <button type="submit" className="cm-p115-btn cm-p115-btn--sm" disabled={searching}>
              {searching ? "搜索中..." : "搜索"}
            </button>
            {searchResults !== null ? (
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm cm-p115-btn--ghost"
                onClick={() => {
                  setSearchText("");
                  setSearchResults(null);
                }}
              >
                清除
              </button>
            ) : null}
          </form>

          <div className="cm-p115-row">
            <Tooltip content="忽略本地缓存，直接从 115 接口刷新当前目录">
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm"
                disabled={loading}
                onClick={() => void loadDir(current.cid, current.path, true)}
              >
                <RefreshIcon width={14} height={14} />
                强制刷新
              </button>
            </Tooltip>
            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--sm cm-p115-btn--primary"
              onClick={() => openDialog({ kind: "mkdir" }, "")}
            >
              <PlusIcon width={14} height={14} />
              新建目录
            </button>
            <Tooltip content="以当前浏览目录作为来源创建 STRM 映射规则">
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm"
                onClick={() => onCreateMappingFromDir(current.cid, current.path)}
              >
                <RouteIcon width={14} height={14} />
                映射当前目录
              </button>
            </Tooltip>
            <Tooltip content="清空当前目录缓存并重新拉取">
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm cm-p115-btn--ghost"
                onClick={async () => {
                  try {
                    await invalidateCloudCache(host, { cid: current.cid });
                    onMessage("已失效当前目录缓存");
                    await loadDir(current.cid, current.path, true);
                  } catch (err) {
                    onError((err as Error).message || "清理缓存失败");
                  }
                }}
              >
                清目录缓存
              </button>
            </Tooltip>
            <Tooltip content="清空所有已缓存的 302 播放直链">
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm cm-p115-btn--ghost"
                onClick={async () => {
                  try {
                    await clearLinkCache(host);
                    onMessage("已清空播放直链缓存");
                  } catch (err) {
                    onError((err as Error).message || "清空直链缓存失败");
                  }
                }}
              >
                清直链缓存
              </button>
            </Tooltip>
          </div>
        </div>

        {selectedEntries.length > 0 ? (
          <div className="cm-p115-batch-bar">
            <span className="cm-p115-row" style={{ fontSize: 13 }}>
              <strong>已选 {selectedEntries.length} 项</strong>
            </span>
            <div className="cm-p115-row">
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm"
                onClick={() => setPicker({ mode: "move", entries: selectedEntries })}
              >
                <MoveIcon width={14} height={14} />
                批量移动
              </button>
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm"
                onClick={() => setPicker({ mode: "copy", entries: selectedEntries })}
              >
                <CopyIcon width={14} height={14} />
                批量复制
              </button>
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm cm-p115-btn--danger"
                onClick={() => openDialog({ kind: "delete", entries: selectedEntries })}
              >
                <TrashIcon width={14} height={14} />
                批量删除
              </button>
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm cm-p115-btn--ghost"
                onClick={() => setSelectedIds(new Set())}
              >
                清空选择
              </button>
            </div>
          </div>
        ) : null}

        {playInfo ? (
          <div className="cm-p115-playbox">
            <div className="cm-p115-between">
              <div className="cm-p115-row">
                <PlayIcon width={14} height={14} />
                <strong style={{ fontSize: 13 }}>{playInfo.name}</strong>
              </div>
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm cm-p115-btn--ghost"
                onClick={() => setPlayInfo(null)}
              >
                收起
              </button>
            </div>
            <div className="cm-p115-playbox__row">
              <span className="cm-p115-pill" data-tone="info">
                302 直链
              </span>
              <span className="cm-p115-playbox__url">
                {playInfo.data.redirect_url || playInfo.data.url}
              </span>
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm"
                onClick={() =>
                  void copyText(playInfo.data.redirect_url || playInfo.data.url, " 302 播放地址")
                }
              >
                <CopyIcon width={13} height={13} />
                复制
              </button>
            </div>
            {playInfo.data.proxy_url ? (
              <div className="cm-p115-playbox__row">
                <span className="cm-p115-pill">代理流</span>
                <span className="cm-p115-playbox__url">{playInfo.data.proxy_url}</span>
                <button
                  type="button"
                  className="cm-p115-btn cm-p115-btn--sm"
                  onClick={() => void copyText(playInfo.data.proxy_url, "代理播放地址")}
                >
                  <CopyIcon width={13} height={13} />
                  复制
                </button>
              </div>
            ) : null}
          </div>
        ) : null}

        <div className="cm-p115-vlist">
          <div className="cm-p115-vlist__grid cm-p115-vlist__head">
            <input
              type="checkbox"
              className="cm-p115-vlist__check"
              checked={allSelected}
              onChange={(e) => toggleSelectAll(e.target.checked)}
              aria-label="全选当前列表"
            />
            <span>名称</span>
            <span>大小</span>
            <span className="cm-p115-col-time">更新时间</span>
            <span style={{ textAlign: "right" }}>操作</span>
          </div>

          {loading && displayItems.length === 0 ? (
            <div className="cm-p115-empty">正在读取目录...</div>
          ) : displayItems.length === 0 ? (
            <div className="cm-p115-empty">
              {searchResults !== null ? "本地缓存中未找到匹配项。" : "此目录为空。"}
            </div>
          ) : (
            <div
              ref={scrollRef}
              className="cm-p115-vlist__scroll"
              role="list"
              aria-label="云盘文件虚拟滚动列表"
            >
              <div
                className="cm-p115-vlist__inner"
                style={{ height: `${rowVirtualizer.getTotalSize()}px` }}
              >
                {rowVirtualizer.getVirtualItems().map((virtualRow) => {
                  const entry = displayItems[virtualRow.index];
                  if (!entry) return null;
                  const media = !entry.is_dir && isMediaFile(entry.name, mediaExts);
                  const checked = selectedIds.has(entry.file_id);
                  return (
                    <div
                      key={virtualRow.key}
                      role="listitem"
                      data-index={virtualRow.index}
                      data-selected={checked ? "true" : "false"}
                      className="cm-p115-vlist__grid cm-p115-vlist__row"
                      style={{ transform: `translateY(${virtualRow.start}px)` }}
                    >
                      <input
                        type="checkbox"
                        className="cm-p115-vlist__check"
                        checked={checked}
                        aria-label={`选择 ${entry.name}`}
                        onChange={(e) => toggleSelectOne(entry.file_id, e.target.checked)}
                      />

                      <div className="cm-p115-vlist__name">
                        <div className="cm-p115-vlist__name-line">
                          {entry.is_dir ? (
                            <button
                              type="button"
                              className="cm-p115-file-btn"
                              style={{ minWidth: 0, maxWidth: "100%" }}
                              onClick={() => enterDir(entry)}
                            >
                              <FolderIcon className="cm-p115-file-icon--dir" />
                              <span className="cm-p115-vlist__name-text">{entry.name}</span>
                            </button>
                          ) : (
                            <>
                              {media ? (
                                <FilmIcon className="cm-p115-file-icon--media" />
                              ) : (
                                <FileIcon className="cm-p115-file-icon--other" />
                              )}
                              <Tooltip content={entry.name} placement="top-start">
                                <span className="cm-p115-vlist__name-text">{entry.name}</span>
                              </Tooltip>
                            </>
                          )}
                        </div>
                        {searchResults !== null && entry.path ? (
                          <div className="cm-p115-faint cm-p115-mono cm-p115-vlist__name-text" style={{ paddingLeft: 24 }}>
                            {entry.path}
                          </div>
                        ) : null}
                      </div>

                      <span className="cm-p115-mono cm-p115-muted" style={{ whiteSpace: "nowrap" }}>
                        {entry.is_dir ? "—" : formatBytes(entry.size)}
                      </span>
                      <span
                        className="cm-p115-mono cm-p115-muted cm-p115-col-time"
                        style={{ whiteSpace: "nowrap" }}
                      >
                        {formatTs(entry.updated_at)}
                      </span>

                      <div className="cm-p115-row-actions">
                        {entry.is_dir ? (
                          <Tooltip content="设为 STRM 映射">
                            <button
                              type="button"
                              className="cm-p115-icon-btn"
                              aria-label={`将 ${entry.name} 设为 STRM 映射`}
                              onClick={() => onCreateMappingFromDir(entry.file_id, entry.path)}
                            >
                              <RouteIcon width={15} height={15} />
                            </button>
                          </Tooltip>
                        ) : (
                          <Tooltip content="获取播放链接">
                            <button
                              type="button"
                              className="cm-p115-icon-btn"
                              aria-label={`获取 ${entry.name} 的播放链接`}
                              onClick={() => void handlePlayUrl(entry)}
                            >
                              <LinkIcon width={15} height={15} />
                            </button>
                          </Tooltip>
                        )}
                        <Tooltip content="重命名">
                          <button
                            type="button"
                            className="cm-p115-icon-btn"
                            aria-label={`重命名 ${entry.name}`}
                            onClick={() => openDialog({ kind: "rename", entry }, entry.name)}
                          >
                            <EditIcon width={15} height={15} />
                          </button>
                        </Tooltip>
                        <Tooltip content="移动到…">
                          <button
                            type="button"
                            className="cm-p115-icon-btn"
                            aria-label={`移动 ${entry.name}`}
                            onClick={() => setPicker({ mode: "move", entries: [entry] })}
                          >
                            <MoveIcon width={15} height={15} />
                          </button>
                        </Tooltip>
                        <Tooltip content="复制到…">
                          <button
                            type="button"
                            className="cm-p115-icon-btn"
                            aria-label={`复制 ${entry.name}`}
                            onClick={() => setPicker({ mode: "copy", entries: [entry] })}
                          >
                            <CopyIcon width={15} height={15} />
                          </button>
                        </Tooltip>
                        <Tooltip content="删除">
                          <button
                            type="button"
                            className="cm-p115-icon-btn cm-p115-icon-btn--danger"
                            aria-label={`删除 ${entry.name}`}
                            onClick={() => openDialog({ kind: "delete", entries: [entry] })}
                          >
                            <TrashIcon width={15} height={15} />
                          </button>
                        </Tooltip>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          )}
        </div>
      </section>

      <CloudFolderPickerModal
        open={picker !== null}
        host={host}
        title={picker?.mode === "move" ? "移动到目标文件夹" : "复制到目标文件夹"}
        description={
          picker
            ? `已选择 ${picker.entries.length} 项：${picker.entries
                .slice(0, 2)
                .map((e) => e.name)
                .join("、")}${picker.entries.length > 2 ? " 等" : ""}`
            : undefined
        }
        confirmLabel={picker?.mode === "move" ? "确认移动" : "确认复制"}
        excludeIds={
          picker?.mode === "move"
            ? picker.entries.filter((e) => e.is_dir).map((e) => e.file_id)
            : []
        }
        onClose={() => setPicker(null)}
        onConfirm={handlePickerConfirm}
      />

      <Modal
        open={dialog !== null}
        title={
          dialog?.kind === "mkdir"
            ? "新建目录"
            : dialog?.kind === "rename"
              ? "重命名"
              : "确认删除"
        }
        description={
          dialog?.kind === "mkdir"
            ? `将在 ${current.path} 下创建新文件夹`
            : dialog?.kind === "delete"
              ? dialog.entries.length === 1
                ? `即将删除「${dialog.entries[0].name}」，请确认操作。`
                : `即将删除所选的 ${dialog.entries.length} 项内容，请确认操作。`
              : dialog
                ? `对象：${dialog.entry.name}`
                : undefined
        }
        onClose={() => setDialog(null)}
        footer={
          <>
            <button type="button" className="cm-p115-btn" onClick={() => setDialog(null)}>
              取消
            </button>
            <button
              type="button"
              className={
                dialog?.kind === "delete"
                  ? "cm-p115-btn cm-p115-btn--danger-solid"
                  : "cm-p115-btn cm-p115-btn--primary"
              }
              disabled={dialogBusy || (dialog?.kind !== "delete" && !dialogValue.trim())}
              onClick={() => void submitDialog()}
            >
              {dialogBusy ? "处理中..." : dialog?.kind === "delete" ? "确认删除" : "确认"}
            </button>
          </>
        }
      >
        {dialog?.kind === "delete" ? (
          <div className="cm-p115-banner" data-tone="warn">
            <span>删除操作会直接作用于 115 云盘（并清理本地目录缓存）。</span>
          </div>
        ) : (
          <label className="cm-p115-field">
            <span className="cm-p115-field__label">
              {dialog?.kind === "mkdir" ? "文件夹名称" : "新名称"}
            </span>
            <input
              className="cm-p115-input"
              value={dialogValue}
              onChange={(e) => setDialogValue(e.target.value)}
              placeholder="请输入名称"
              autoFocus
            />
          </label>
        )}
      </Modal>
    </div>
  );
}
