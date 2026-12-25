import { useState } from "react";
import type { PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

import {
  type OfflineTaskResult,
  type OverviewResponse,
  type ShareFile,
  addOfflineUrls,
  formatBytes,
  listShare,
  saveShare,
} from "../api";
import { DownloadIcon, FileIcon, FolderIcon, ShareIcon } from "../icons";
import { CloudFolderPickerModal } from "./CloudFolderPickerModal";

interface ShareTabProps {
  host: PluginHostSDK;
  overview: OverviewResponse | null;
  onError: (msg: string | null) => void;
  onMessage: (msg: string | null) => void;
}

export function ShareTab({ host, overview, onError, onMessage }: ShareTabProps) {
  const [shareUrl, setShareUrl] = useState("");
  const [shareFiles, setShareFiles] = useState<ShareFile[]>([]);
  const [selected, setSelected] = useState<string[]>([]);
  const [targetFolder, setTargetFolder] = useState({ cid: "0", path: "/ (根目录)" });
  const [busy, setBusy] = useState<string | null>(null);

  const [offlineFolder, setOfflineFolder] = useState({ cid: "0", path: "/ (根目录)" });
  const [offlineUrls, setOfflineUrls] = useState("");
  const [offlineResults, setOfflineResults] = useState<OfflineTaskResult[]>([]);

  const [pickerTarget, setPickerTarget] = useState<"share" | "offline" | null>(null);

  if (!overview?.capabilities.has_cookie) {
    return (
      <section className="cm-p115-panel">
        <div className="cm-p115-empty">
          <ShareIcon width={28} height={28} />
          <div>分享转存与离线下载仅支持 Cookie 通道，请先在「账号与授权」完成 Cookie 登录。</div>
        </div>
      </section>
    );
  }

  const handleParse = async () => {
    if (!shareUrl.trim()) return;
    setBusy("parse");
    onError(null);
    onMessage(null);
    try {
      const res = await listShare(host, shareUrl.trim());
      setShareFiles(res.items);
      setSelected(res.items.map((i) => i.file_id));
    } catch (err) {
      onError((err as Error).message || "解析分享链接失败");
    } finally {
      setBusy(null);
    }
  };

  const handleSave = async () => {
    if (!shareUrl.trim() || selected.length === 0) return;
    setBusy("save");
    onError(null);
    onMessage(null);
    try {
      const res = await saveShare(host, shareUrl.trim(), targetFolder.cid || "0", selected);
      onMessage(`已转存 ${res.saved} 项到 ${targetFolder.path}`);
    } catch (err) {
      onError((err as Error).message || "转存分享失败");
    } finally {
      setBusy(null);
    }
  };

  const handleOffline = async () => {
    const urls = offlineUrls
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter(Boolean);
    if (urls.length === 0) return;
    setBusy("offline");
    onError(null);
    onMessage(null);
    try {
      const res = await addOfflineUrls(host, offlineFolder.cid || "0", urls);
      setOfflineResults(res.results);
      onMessage(`已提交 ${res.results.length} 条离线任务到 ${offlineFolder.path}`);
    } catch (err) {
      onError((err as Error).message || "提交离线下载失败");
    } finally {
      setBusy(null);
    }
  };

  const allSelected = shareFiles.length > 0 && selected.length === shareFiles.length;

  return (
    <>
      <div className="cm-p115-two-col">
        <section className="cm-p115-panel">
          <div className="cm-p115-panel__head">
            <div>
              <h3 className="cm-p115-panel__title">
                <ShareIcon />
                分享链接转存
              </h3>
              <p className="cm-p115-panel__desc">支持 115 分享链接及提取码，解析后勾选需要转存的条目。</p>
            </div>
          </div>

          <label className="cm-p115-field">
            <span className="cm-p115-field__label">分享链接</span>
            <input
              className="cm-p115-input"
              value={shareUrl}
              onChange={(e) => setShareUrl(e.target.value)}
              placeholder="https://115.com/s/...?password=xxxx"
            />
          </label>

          <div className="cm-p115-row">
            <span className="cm-p115-path-chip" style={{ flex: 1, minWidth: 120 }}>
              <FolderIcon width={13} height={13} className="cm-p115-file-icon--dir" />
              {targetFolder.path}
            </span>
            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--sm"
              onClick={() => setPickerTarget("share")}
            >
              选择目录
            </button>
          </div>

          <div className="cm-p115-row">
            <button
              type="button"
              className="cm-p115-btn"
              disabled={busy !== null || !shareUrl.trim()}
              onClick={() => void handleParse()}
            >
              {busy === "parse" ? "解析中..." : "解析链接"}
            </button>
            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--primary"
              disabled={busy !== null || selected.length === 0}
              onClick={() => void handleSave()}
            >
              {busy === "save" ? "转存中..." : `转存已选 (${selected.length})`}
            </button>
          </div>

          {shareFiles.length > 0 ? (
            <div className="cm-p115-table-wrap">
              <table className="cm-p115-table">
                <thead>
                  <tr>
                    <th style={{ width: 34 }}>
                      <input
                        type="checkbox"
                        checked={allSelected}
                        onChange={(e) =>
                          setSelected(e.target.checked ? shareFiles.map((f) => f.file_id) : [])
                        }
                        aria-label="全选分享文件"
                      />
                    </th>
                    <th>名称</th>
                    <th style={{ width: 100 }}>大小</th>
                  </tr>
                </thead>
                <tbody>
                  {shareFiles.map((f) => (
                    <tr key={f.file_id}>
                      <td>
                        <input
                          type="checkbox"
                          checked={selected.includes(f.file_id)}
                          onChange={(e) =>
                            setSelected((prev) =>
                              e.target.checked
                                ? [...prev, f.file_id]
                                : prev.filter((id) => id !== f.file_id),
                            )
                          }
                        />
                      </td>
                      <td>
                        <div className="cm-p115-file-cell">
                          {f.is_dir ? (
                            <FolderIcon className="cm-p115-file-icon--dir" />
                          ) : (
                            <FileIcon className="cm-p115-file-icon--other" />
                          )}
                          <span>{f.file_name}</span>
                        </div>
                      </td>
                      <td className="cm-p115-mono cm-p115-muted">
                        {f.is_dir ? "—" : formatBytes(f.file_size)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : null}
        </section>

        <section className="cm-p115-panel">
          <div className="cm-p115-panel__head">
            <div>
              <h3 className="cm-p115-panel__title">
                <DownloadIcon />
                批量离线下载
              </h3>
              <p className="cm-p115-panel__desc">每行一条磁力链接、ed2k 或 HTTP 下载地址。</p>
            </div>
          </div>

          <div className="cm-p115-field">
            <span className="cm-p115-field__label">保存目录</span>
            <div className="cm-p115-row">
              <span className="cm-p115-path-chip" style={{ flex: 1, minWidth: 120 }}>
                <FolderIcon width={13} height={13} className="cm-p115-file-icon--dir" />
                {offlineFolder.path}
              </span>
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm"
                onClick={() => setPickerTarget("offline")}
              >
                选择目录
              </button>
            </div>
          </div>

          <label className="cm-p115-field">
            <span className="cm-p115-field__label">下载链接列表</span>
            <textarea
              className="cm-p115-textarea cm-p115-mono"
              rows={5}
              value={offlineUrls}
              onChange={(e) => setOfflineUrls(e.target.value)}
              placeholder={"magnet:?xt=urn:btih:...\ned2k://|file|..."}
            />
          </label>

          <div className="cm-p115-row">
            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--primary"
              disabled={busy !== null || !offlineUrls.trim()}
              onClick={() => void handleOffline()}
            >
              <DownloadIcon width={14} height={14} />
              {busy === "offline" ? "提交中..." : "提交离线任务"}
            </button>
          </div>

          {offlineResults.length > 0 ? (
            <div className="cm-p115-stack-sm">
              {offlineResults.map((r, i) => (
                <div key={i} className="cm-p115-banner" data-tone={r.ok ? "ok" : "danger"}>
                  <span className="cm-p115-mono" style={{ overflow: "hidden", textOverflow: "ellipsis" }}>
                    {r.url}
                  </span>
                  <span className="cm-p115-pill" data-tone={r.ok ? "ok" : "danger"}>
                    {r.ok ? "已添加" : r.message || "失败"}
                  </span>
                </div>
              ))}
            </div>
          ) : null}
        </section>
      </div>

      <CloudFolderPickerModal
        open={pickerTarget !== null}
        host={host}
        title={pickerTarget === "share" ? "选择转存目标目录" : "选择离线下载目录"}
        confirmLabel="选择此目录"
        onClose={() => setPickerTarget(null)}
        onConfirm={(target) => {
          const picked = { cid: target.cid, path: target.path === "/" ? "/ (根目录)" : target.path };
          if (pickerTarget === "share") setTargetFolder(picked);
          else setOfflineFolder(picked);
          setPickerTarget(null);
        }}
      />
    </>
  );
}
