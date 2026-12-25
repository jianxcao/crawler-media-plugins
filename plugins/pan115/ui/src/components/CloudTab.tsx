import { useCallback, useEffect, useState } from "react";
import type { PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

import {
  type CloudEntry,
  type OverviewResponse,
  type PlayUrlResponse,
  clearLinkCache,
  copyCloud,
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
import { Modal } from "./Modal";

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
  | { kind: "move"; entry: CloudEntry }
  | { kind: "copy"; entry: CloudEntry }
  | { kind: "delete"; entry: CloudEntry }
  | null;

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

  const [searchText, setSearchText] = useState("");
  const [searching, setSearching] = useState(false);
  const [searchResults, setSearchResults] = useState<CloudEntry[] | null>(null);

  const [playInfo, setPlayInfo] = useState<{ name: string; data: PlayUrlResponse } | null>(null);
  const [dialog, setDialog] = useState<DialogState>(null);
  const [dialogValue, setDialogValue] = useState("");
  const [dialogBusy, setDialogBusy] = useState(false);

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

  const enterDir = (entry: CloudEntry) => {
    const nextPath = entry.path || (current.path === "/" ? `/${entry.name}` : `${current.path}/${entry.name}`);
    setCrumbs((prev) => [...prev, { cid: entry.file_id, name: entry.name, path: nextPath }]);
  };

  const jumpToCrumb = (idx: number) => {
    setCrumbs((prev) => prev.slice(0, idx + 1));
    setSearchResults(null);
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
      const res = await searchCloud(host, q, 100);
      setSearchResults(res.items);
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
    try {
      await navigator.clipboard.writeText(text);
      onMessage(`已复制${label}`);
    } catch {
      onMessage(`请手动复制：${text}`);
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
      } else if (dialog.kind === "move") {
        const cid = dialogValue.trim();
        if (!cid) return;
        await moveCloud(host, [dialog.entry.file_id], cid, current.cid);
        onMessage(`已移动到 CID ${cid}`);
      } else if (dialog.kind === "copy") {
        const cid = dialogValue.trim();
        if (!cid) return;
        await copyCloud(host, [dialog.entry.file_id], cid);
        onMessage(`已复制到 CID ${cid}`);
      } else if (dialog.kind === "delete") {
        await deleteCloud(host, [dialog.entry.file_id], current.cid);
        onMessage(`已删除 ${dialog.entry.name}`);
      }
      setDialog(null);
      await loadDir(current.cid, current.path, true);
    } catch (err) {
      onError((err as Error).message || "操作失败");
    } finally {
      setDialogBusy(false);
    }
  };

  const displayItems = searchResults ?? items;
  const mediaExts = overview?.config.strm.media_exts;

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
            <span
              className="cm-p115-pill"
              data-tone={source === "remote" ? "info" : "ok"}
              title={syncedAt ? `同步于 ${formatTs(syncedAt)}` : undefined}
            >
              <span className="cm-p115-dot" data-tone={source === "remote" ? "info" : "ok"} />
              {source === "remote" ? "远端实时" : "本地缓存"}
              {syncedAt > 0 ? ` · ${formatTs(syncedAt)}` : ""}
            </span>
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
                清除搜索
              </button>
            ) : null}
          </form>

          <div className="cm-p115-row">
            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--sm"
              disabled={loading}
              onClick={() => void loadDir(current.cid, current.path, true)}
            >
              <RefreshIcon width={14} height={14} />
              强制刷新
            </button>
            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--sm cm-p115-btn--primary"
              onClick={() => openDialog({ kind: "mkdir" }, "")}
            >
              <PlusIcon width={14} height={14} />
              新建目录
            </button>
            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--sm"
              onClick={() => {
                void onCreateMappingFromDir(current.cid, current.path);
              }}
            >
              <RouteIcon width={14} height={14} />
              映射当前目录
            </button>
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
          </div>
        </div>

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
              <span className="cm-p115-playbox__url">{playInfo.data.redirect_url || playInfo.data.url}</span>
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

        <div className="cm-p115-table-wrap">
          <table className="cm-p115-table">
            <thead>
              <tr>
                <th>名称</th>
                <th style={{ width: 110 }}>大小</th>
                <th style={{ width: 120 }} className="cm-p115-col-time">更新时间</th>
                <th style={{ width: 190, textAlign: "right" }}>操作</th>
              </tr>
            </thead>
            <tbody>
              {loading && displayItems.length === 0 ? (
                <tr>
                  <td colSpan={4}>
                    <div className="cm-p115-empty">正在读取目录...</div>
                  </td>
                </tr>
              ) : displayItems.length === 0 ? (
                <tr>
                  <td colSpan={4}>
                    <div className="cm-p115-empty">
                      {searchResults !== null ? "本地缓存中未找到匹配项。" : "此目录为空。"}
                    </div>
                  </td>
                </tr>
              ) : (
                displayItems.map((entry) => {
                  const media = !entry.is_dir && isMediaFile(entry.name, mediaExts);
                  return (
                    <tr key={entry.file_id}>
                      <td>
                        <div className="cm-p115-file-cell">
                          {entry.is_dir ? (
                            <button
                              type="button"
                              className="cm-p115-file-btn"
                              onClick={() => enterDir(entry)}
                            >
                              <FolderIcon className="cm-p115-file-icon--dir" />
                              <span>{entry.name}</span>
                            </button>
                          ) : (
                            <>
                              {media ? (
                                <FilmIcon className="cm-p115-file-icon--media" />
                              ) : (
                                <FileIcon className="cm-p115-file-icon--other" />
                              )}
                              <span>{entry.name}</span>
                            </>
                          )}
                        </div>
                        {searchResults !== null && entry.path ? (
                          <div className="cm-p115-faint cm-p115-mono" style={{ paddingLeft: 24 }}>
                            {entry.path}
                          </div>
                        ) : null}
                      </td>
                      <td className="cm-p115-mono cm-p115-muted">
                        {entry.is_dir ? "—" : formatBytes(entry.size)}
                      </td>
                      <td className="cm-p115-mono cm-p115-muted cm-p115-col-time" style={{ whiteSpace: "nowrap" }}>
                        {formatTs(entry.updated_at)}
                      </td>
                      <td style={{ textAlign: "right" }}>
                        <div className="cm-p115-row-actions">
                          {entry.is_dir ? (
                            <button
                              type="button"
                              className="cm-p115-icon-btn"
                              title="设为 STRM 映射"
                              aria-label={`将 ${entry.name} 设为 STRM 映射`}
                              onClick={() => onCreateMappingFromDir(entry.file_id, entry.path)}
                            >
                              <RouteIcon width={15} height={15} />
                            </button>
                          ) : (
                            <button
                              type="button"
                              className="cm-p115-icon-btn"
                              title="获取播放链接"
                              aria-label={`获取 ${entry.name} 的播放链接`}
                              onClick={() => void handlePlayUrl(entry)}
                            >
                              <LinkIcon width={15} height={15} />
                            </button>
                          )}
                          <button
                            type="button"
                            className="cm-p115-icon-btn"
                            title="重命名"
                            aria-label={`重命名 ${entry.name}`}
                            onClick={() => openDialog({ kind: "rename", entry }, entry.name)}
                          >
                            <EditIcon width={15} height={15} />
                          </button>
                          <button
                            type="button"
                            className="cm-p115-icon-btn"
                            title="移动到 CID"
                            aria-label={`移动 ${entry.name}`}
                            onClick={() => openDialog({ kind: "move", entry }, "")}
                          >
                            <MoveIcon width={15} height={15} />
                          </button>
                          <button
                            type="button"
                            className="cm-p115-icon-btn"
                            title="复制到 CID"
                            aria-label={`复制 ${entry.name}`}
                            onClick={() => openDialog({ kind: "copy", entry }, "")}
                          >
                            <CopyIcon width={15} height={15} />
                          </button>
                          <button
                            type="button"
                            className="cm-p115-icon-btn cm-p115-icon-btn--danger"
                            title="删除"
                            aria-label={`删除 ${entry.name}`}
                            onClick={() => openDialog({ kind: "delete", entry }, "")}
                          >
                            <TrashIcon width={15} height={15} />
                          </button>
                        </div>
                      </td>
                    </tr>
                  );
                })
              )}
            </tbody>
          </table>
        </div>
      </section>

      <Modal
        open={dialog !== null}
        title={
          dialog?.kind === "mkdir"
            ? "新建目录"
            : dialog?.kind === "rename"
              ? "重命名"
              : dialog?.kind === "move"
                ? "移动到目标目录"
                : dialog?.kind === "copy"
                  ? "复制到目标目录"
                  : "确认删除"
        }
        description={
          dialog?.kind === "mkdir"
            ? `将在 ${current.path} 下创建新文件夹`
            : dialog?.kind === "delete"
              ? `即将删除「${dialog.entry.name}」，请确认操作。`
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
              {dialog?.kind === "mkdir"
                ? "文件夹名称"
                : dialog?.kind === "rename"
                  ? "新名称"
                  : "目标目录 CID（根目录填 0）"}
            </span>
            <input
              className={`cm-p115-input${dialog?.kind === "move" || dialog?.kind === "copy" ? " cm-p115-mono" : ""}`}
              value={dialogValue}
              onChange={(e) => setDialogValue(e.target.value)}
              placeholder={dialog?.kind === "move" || dialog?.kind === "copy" ? "例如 0" : "请输入名称"}
              autoFocus
            />
          </label>
        )}
      </Modal>
    </div>
  );
}
