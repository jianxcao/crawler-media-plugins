import "./style.css";

import { useCallback, useEffect, useRef, useState } from "react";
import { isTerminalOperation, type PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatBadge, StatusPill } from "@crawler-media/plugin-ui-kit";

import { DonutChart, PrecisionBanner, TrendChart } from "./Charts";
import {
  type SummaryResponse,
  fetchSummary,
  formatBonus,
  formatBytes,
  formatTraffic,
  refreshStats,
} from "./shared";

export default function SiteStatisticPage({ host }: PluginSurfaceProps) {
  const [summary, setSummary] = useState<SummaryResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [busySite, setBusySite] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const stopWatchRef = useRef<(() => void) | null>(null);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      stopWatchRef.current?.();
      stopWatchRef.current = null;
    };
  }, []);

  const load = useCallback(async () => {
    setError(null);
    try {
      const data = await fetchSummary(host);
      if (mountedRef.current) setSummary(data);
    } catch (err) {
      if (mountedRef.current) setError((err as Error).message || "读取站点流量统计失败");
    } finally {
      if (mountedRef.current) setLoading(false);
    }
  }, [host]);

  useEffect(() => {
    void load();
  }, [load]);

  const handleRefreshAll = async (sendNotify = false) => {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      const data = await refreshStats(host, { send_notify: sendNotify });
      if (!mountedRef.current) return;
      setSummary(data);
      if (sendNotify) {
        if (data.notify_result && !data.notify_result.sent) {
          setError(data.notify_result.reason || "已刷新，但未发送通知");
        } else {
          setMessage(data.notify_result?.reason || "已刷新并提交统计通知");
        }
      } else {
        setMessage("全部站点数据已刷新");
      }
    } catch (err) {
      if (mountedRef.current) setError((err as Error).message || "刷新站点数据失败");
    } finally {
      if (mountedRef.current) setBusy(false);
    }
  };

  const handleRefreshOne = async (siteId: string) => {
    setBusySite(siteId);
    setError(null);
    setMessage(null);
    try {
      const data = await refreshStats(host, { site_id: siteId, send_notify: false });
      if (!mountedRef.current) return;
      setSummary(data);
      setMessage("单站数据已刷新");
    } catch (err) {
      if (mountedRef.current) setError((err as Error).message || "刷新站点失败");
    } finally {
      if (mountedRef.current) setBusySite(null);
    }
  };

  const handleRunCollectTask = async () => {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      const tasks = await host.tasks.list({ limit: 50 });
      const collectTask = tasks.items.find((t) => t.task_id === "collect");
      if (!collectTask) {
        if (mountedRef.current) {
          setBusy(false);
          setError("未找到 collect 采集任务");
        }
        return;
      }
      const op = await host.tasks.run(
        "collect",
        { force_refresh: true },
        {
          expectedRevision: collectTask.definition_revision,
          idempotencyKey: `site-stat-ui-${Date.now()}`,
        },
      );
      if (!mountedRef.current) return;
      setMessage(`采集任务已提交（${op.operation_id.slice(0, 8)}），稍后自动更新`);
      stopWatchRef.current?.();
      stopWatchRef.current = host.operations.watch(op.operation_id, (state) => {
        if (isTerminalOperation(state.state)) {
          stopWatchRef.current?.();
          stopWatchRef.current = null;
          if (!mountedRef.current) return;
          setBusy(false);
          void load();
        }
      });
    } catch (err) {
      if (!mountedRef.current) return;
      setBusy(false);
      setError((err as Error).message || "提交采集任务失败");
    }
  };

  const uploadSlices = (summary?.sites ?? [])
    .filter((s) => (s.upload_delta ?? 0) > 0)
    .map((s) => ({
      label: s.name,
      value: s.upload_delta ?? 0,
      approximate: s.upload_approximate,
    }));
  const downloadSlices = (summary?.sites ?? [])
    .filter((s) => (s.download_delta ?? 0) > 0)
    .map((s) => ({
      label: s.name,
      value: s.download_delta ?? 0,
      approximate: s.download_approximate,
    }));

  return (
    <div className="cm-stat-stack">
      <Card
        title="站点数据统计"
        description={
          loading
            ? "正在加载站点快照..."
            : `统计日期：${summary?.data_date_label ?? "-"} · 启用站点 ${summary?.sites.length ?? 0} 个`
        }
        actions={
          <ActionBar
            items={[
              {
                id: "task-collect",
                label: "后台采集",
                disabled: busy,
                onClick: () => void handleRunCollectTask(),
              },
              {
                id: "notify",
                label: "刷新并推送通知",
                disabled: busy,
                onClick: () => void handleRefreshAll(true),
              },
              {
                id: "refresh-all",
                label: busy ? "刷新中..." : "立即刷新全部",
                tone: "primary",
                disabled: busy,
                onClick: () => void handleRefreshAll(false),
              },
            ]}
          />
        }
      >
        <div className="cm-stat-stack">
          {error && <StatusPill label={error} tone="danger" />}
          {message && <StatusPill label={message} tone="ok" />}
          {summary && (
            <>
              <PrecisionBanner
                note={summary.precision_note}
                warnings={summary.precision_warnings}
              />
              <div className="cm-stat-grid">
                <StatBadge
                  label="总上传量"
                  value={formatTraffic(summary.total_uploaded, summary.upload_approximate)}
                  tone="ok"
                />
                <StatBadge
                  label="总下载量"
                  value={formatTraffic(summary.total_downloaded, summary.download_approximate)}
                />
                <StatBadge
                  label="今日上传增量"
                  value={formatTraffic(summary.today_upload_delta, summary.upload_approximate, true)}
                  tone="ok"
                />
                <StatBadge
                  label="今日下载增量"
                  value={formatTraffic(summary.today_download_delta, summary.download_approximate, true)}
                />
                <StatBadge
                  label="总做种数"
                  value={summary.total_seeding.toLocaleString("zh-CN")}
                />
                <StatBadge
                  label="总做种体积"
                  value={formatBytes(summary.total_seeding_size)}
                />
              </div>
              <div className="cm-stat-charts">
                <DonutChart
                  title={`上传增量（${summary.data_date_label}）`}
                  totalLabel={`共 ${formatTraffic(summary.today_upload_delta, summary.upload_approximate, true)}`}
                  slices={uploadSlices}
                />
                <DonutChart
                  title={`下载增量（${summary.data_date_label}）`}
                  totalLabel={`共 ${formatTraffic(summary.today_download_delta, summary.download_approximate, true)}`}
                  slices={downloadSlices}
                />
              </div>
              <TrendChart trend={summary.trend} />
            </>
          )}
        </div>
      </Card>

      <Card title="各站点数据明细">
        {!summary || summary.sites.length === 0 ? (
          <p className="cm-stat-muted">暂无站点快照数据，请点击「立即刷新全部」开始采集。</p>
        ) : (
          <div className="cm-stat-table-wrap">
            <table className="cm-stat-table">
              <thead>
                <tr>
                  <th>站点</th>
                  <th>数据日期</th>
                  <th>用户名</th>
                  <th>等级</th>
                  <th>上传量</th>
                  <th>今日上传</th>
                  <th>下载量</th>
                  <th>今日下载</th>
                  <th>分享率</th>
                  <th>魔力值</th>
                  <th>做种数</th>
                  <th>做种体积</th>
                  <th>操作</th>
                </tr>
              </thead>
              <tbody>
                {summary.sites.map((row) => (
                  <tr key={row.site_id}>
                    <td>
                      <strong>{row.name}</strong>
                      {row.error && (
                        <div className="cm-stat-muted" title={row.error}>
                          采集失败
                        </div>
                      )}
                    </td>
                    <td>{row.updated_day || "—"}</td>
                    <td>{row.username || "—"}</td>
                    <td className="cm-stat-level-cell" title={row.user_level ?? undefined}>
                      {row.user_level || "—"}
                    </td>
                    <td className="cm-stat-up">
                      {formatTraffic(row.uploaded, row.upload_approximate)}
                    </td>
                    <td className="cm-stat-up">
                      {formatTraffic(row.upload_delta, row.upload_approximate, true)}
                    </td>
                    <td className="cm-stat-down">
                      {formatTraffic(row.downloaded, row.download_approximate)}
                    </td>
                    <td className="cm-stat-down">
                      {formatTraffic(row.download_delta, row.download_approximate, true)}
                    </td>
                    <td>{row.ratio !== null ? row.ratio.toFixed(3) : "—"}</td>
                    <td>{formatBonus(row.bonus)}</td>
                    <td>{row.seeding !== null ? row.seeding : "—"}</td>
                    <td>{formatBytes(row.seeding_size)}</td>
                    <td>
                      <button
                        type="button"
                        disabled={busy || busySite === row.site_id}
                        onClick={() => void handleRefreshOne(row.site_id)}
                      >
                        {busySite === row.site_id ? "刷新中..." : "刷新"}
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
    </div>
  );
}
