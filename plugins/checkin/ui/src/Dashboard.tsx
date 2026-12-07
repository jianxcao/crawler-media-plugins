import "./style.css";

import { useEffect, useState } from "react";
import type { PluginSurfaceProps, Receipt } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatBadge, StatusPill } from "@crawler-media/plugin-ui-kit";

import { formatIsoShort, loadCheckinContext, receiptLabel, receiptTone } from "./shared";

export default function CheckinDashboard({ host }: PluginSurfaceProps) {
  const [siteCount, setSiteCount] = useState(0);
  const [activeSiteName, setActiveSiteName] = useState<string>("");
  const [latest, setLatest] = useState<Receipt | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setError(null);
    loadCheckinContext(host)
      .then((res) => {
        if (cancelled) return;
        setSiteCount(res.sites.length);
        const activeSite = res.sites.find((s) => s.id === res.activeSiteId);
        setActiveSiteName(activeSite?.name ?? "");
        setLatest(res.receipts[0] ?? null);
      })
      .catch((err) => {
        if (!cancelled) {
          setError((err as Error).message || "读取站点签到状态失败");
        }
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [host]);

  const latestHint = activeSiteName
    ? latest
      ? `${activeSiteName} · ${formatIsoShort(latest.observed_at)}`
      : `站点：${activeSiteName}`
    : undefined;

  return (
    <Card
      title="站点签到状态"
      description={
        loading
          ? "正在同步站点回执..."
          : error
            ? "读取站点签到状态失败"
            : activeSiteName
              ? `已接入 ${siteCount} 个站点（展示站点：${activeSiteName}）`
              : `已接入 ${siteCount} 个站点`
      }
      actions={
        error ? (
          <StatusPill label="加载失败" tone="danger" />
        ) : latest ? (
          <StatusPill label={receiptLabel(latest.state)} tone={receiptTone(latest.state)} />
        ) : undefined
      }
      footer={
        <ActionBar
          align="end"
          items={[
            {
              id: "open-app",
              label: "打开签到工作台",
              tone: "primary",
              onClick: () => void host.navigation.open("plugin", { surface_id: "app" }),
            },
          ]}
        />
      }
    >
      {error ? (
        <p role="alert">{error}</p>
      ) : (
        <div className="cm-checkin-stats">
          <StatBadge label="接入站点数" value={siteCount} />
          <StatBadge
            label="最新状态"
            value={latest ? receiptLabel(latest.state) : "暂无记录"}
            hint={latestHint}
            tone={latest ? receiptTone(latest.state) : "neutral"}
          />
        </div>
      )}
    </Card>
  );
}
