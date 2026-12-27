import { useCallback, useEffect, useState } from "react";
import type { PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

import { type UploadJobRecord, fetchUploads, formatBytes, formatTs } from "../api";
import { describeUpload } from "../uploadStatus";
import { RefreshIcon, UploadIcon } from "../icons";

interface UploadsTabProps {
  host: PluginHostSDK;
}

export function UploadsTab({ host }: UploadsTabProps) {
  const [items, setItems] = useState<UploadJobRecord[]>([]);
  const [loading, setLoading] = useState(false);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const res = await fetchUploads(host);
      setItems(res.items);
    } finally {
      setLoading(false);
    }
  }, [host]);

  useEffect(() => {
    void load();
  }, [load]);

  return (
    <section className="cm-p115-panel">
      <div className="cm-p115-panel__head">
        <div>
          <h3 className="cm-p115-panel__title">
            <UploadIcon />
            上传队列
          </h3>
          <p className="cm-p115-panel__desc">
            进度仅表示上传进度。宿主确认后才显示已替换。手动上传保留本地文件。
          </p>
        </div>
        <button
          type="button"
          className="cm-p115-btn cm-p115-btn--sm"
          disabled={loading}
          onClick={() => void load()}
        >
          <RefreshIcon width={14} height={14} />
          刷新队列
        </button>
      </div>

      <div className="cm-p115-table-wrap">
        <table className="cm-p115-table">
          <thead>
            <tr>
              <th>文件</th>
              <th style={{ width: 100 }}>大小</th>
              <th style={{ width: 150 }}>进度</th>
              <th style={{ width: 130 }}>状态</th>
              <th style={{ width: 120 }}>更新时间</th>
            </tr>
          </thead>
          <tbody>
            {items.length === 0 ? (
              <tr>
                <td colSpan={5}>
                  <div className="cm-p115-empty">
                    <UploadIcon width={24} height={24} />
                    <span>暂无上传任务记录。</span>
                  </div>
                </td>
              </tr>
            ) : (
              items.map((job) => (
                <tr key={job.id}>
                  <td>
                    <div className="cm-p115-mono">{job.relative_path || job.local_path}</div>
                    <div className="cm-p115-faint cm-p115-mono">目标 {job.target_dir}</div>
                    {job.status === "needs_review" && (
                      <div className="cm-p115-mono cm-p115-muted">
                        请在云端核对 {job.cloud_name}（父目录 ID {job.cloud_parent_id}）
                        {job.cloud_file_id && `，文件 ID ${job.cloud_file_id}`}
                        {job.content_sha1 && <div>SHA-1 {job.content_sha1}</div>}
                      </div>
                    )}
                    {job.error ? (
                      <div style={{ color: "var(--danger)", fontSize: 11 }}>{job.error}</div>
                    ) : null}
                  </td>
                  <td className="cm-p115-mono cm-p115-muted">{formatBytes(job.size_bytes)}</td>
                  <td>
                    <div className="cm-p115-stack-sm" style={{ gap: 4 }}>
                      <div className="cm-p115-progress">
                        <div
                          className="cm-p115-progress__bar"
                          data-tone={describeUpload(job.status).tone}
                          style={{ width: `${Math.max(0, Math.min(100, job.progress_pct))}%` }}
                        />
                      </div>
                      <span className="cm-p115-faint cm-p115-mono">{job.progress_pct.toFixed(0)}%</span>
                    </div>
                  </td>
                  <td>
                    <div className="cm-p115-row" style={{ gap: 4 }}>
                      <span
                        className="cm-p115-pill"
                        data-tone={describeUpload(job.status).tone}
                      >
                        {describeUpload(job.status).text}
                      </span>
                      {job.rapid_hit ? (
                        <span className="cm-p115-pill" data-tone="ok">
                          秒传
                        </span>
                      ) : null}
                    </div>
                  </td>
                  <td className="cm-p115-mono cm-p115-muted">{formatTs(job.updated_at)}</td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>
    </section>
  );
}
