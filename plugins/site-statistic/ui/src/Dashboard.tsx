import "./style.css";

import { useEffect, useState } from "react";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatBadge, StatusPill } from "@crawler-media/plugin-ui-kit";

import { DonutChart, PrecisionBanner } from "./Charts";
import { type SummaryResponse, fetchSummary, formatBytes, formatTraffic } from "./shared";

export default function SiteStatisticDashboard({ host }: PluginSurfaceProps) {
  const [summary, setSummary] = useState<SummaryResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setError(null);
    fetchSummary(host)
      .then((res) => {
        if (!cancelled) setSummary(res);
      })
      .catch((err) => {
        if (!cancelled) setError((err as Error).message || "读取站点流量统计失败");
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [host]);

  const mode = summary?.dashboard_type ?? "today";
  const showTotal = mode === "total" || mode === "all";
  const showToday = mode === "today" || mode === "all";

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
    <Card
      title="站点流量统计"
      description={
        loading
          ? "正在加载站点快照..."
          : error
            ? "读取统计数据失败"
            : `统计日期：${summary?.data_date_label ?? "-"} · 共 ${summary?.sites.length ?? 0} 个站点`
      }
      actions={error ? <StatusPill label="加载失败" tone="danger" /> : undefined}
      footer={
        <ActionBar
          align="end"
          items={[
            {
              id: "open-app",
              label: "打开流量统计工作台",
              tone: "primary",
              onClick: () => void host.navigation.open("plugin", { surface_id: "app" }),
            },
          ]}
        />
      }
    >
      {error ? (
        <p role="alert" className="cm-stat-muted">
          {error}
        </p>
      ) : (
        <div className="cm-stat-stack">
          {summary && (
            <PrecisionBanner
              note={summary.precision_note}
              warnings={summary.precision_warnings}
            />
          )}
          {showTotal && summary && (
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
                label="总做种数"
                value={summary.total_seeding.toLocaleString("zh-CN")}
              />
              <StatBadge
                label="总做种体积"
                value={formatBytes(summary.total_seeding_size)}
              />
            </div>
          )}
          {showToday && summary && (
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
          )}
        </div>
      )}
    </Card>
  );
}
