import "./style.css";

import { useEffect, useState } from "react";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatBadge, StatusPill } from "@crawler-media/plugin-ui-kit";

import {
  type BoostFullSnapshot,
  diskStatusLabel,
  diskStatusTone,
  formatBytes,
  formatSpeed,
} from "./shared";

export default function BoostDashboard({ host }: PluginSurfaceProps) {
  const [snap, setSnap] = useState<BoostFullSnapshot | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setError(null);
    host
      .query("boost.snapshot", {})
      .then((res) => {
        if (!cancelled) setSnap(res as unknown as BoostFullSnapshot);
      })
      .catch((err) => {
        if (!cancelled) {
          setError((err as Error).message || "读取刷流概览失败");
        }
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [host]);

  const tasks = snap?.tasks ?? [];
  const totalUp = tasks.reduce((sum, t) => sum + (t.upload_speed ?? 0), 0);
  const totalDl = tasks.reduce((sum, t) => sum + (t.download_speed ?? 0), 0);

  return (
    <Card
      title="自动刷流遥测 (cm.boost)"
      description={
        loading
          ? "正在加载配额账本..."
          : error
            ? "读取刷流账本失败"
            : `托管任务 ${tasks.length} 个`
      }
      actions={
        snap ? (
          <StatusPill
            label={`磁盘 ${diskStatusLabel(snap.disk.status)}`}
            tone={diskStatusTone(snap.disk.status)}
          />
        ) : error ? (
          <StatusPill label="加载失败" tone="danger" />
        ) : undefined
      }
      footer={
        <ActionBar
          align="end"
          items={[
            {
              id: "open-boost-app",
              label: "打开刷流管理",
              tone: "primary",
              onClick: () => void host.navigation.open("plugin", { surface_id: "app" }),
            },
          ]}
        />
      }
    >
      {error ? (
        <p role="alert" className="cm-boost-muted">
          {error}
        </p>
      ) : (
        <div className="cm-boost-stats">
          <StatBadge label="实时速率" value={`↑ ${formatSpeed(totalUp)}`} hint={`↓ ${formatSpeed(totalDl)}`} />
          <StatBadge label="已用空间" value={formatBytes(snap?.used_bytes)} />
          <StatBadge label="预留空间" value={formatBytes(snap?.reserved_bytes)} />
          <StatBadge
            label="待清理文件"
            value={formatBytes(snap?.retained_file_bytes)}
            tone={(snap?.retained_file_bytes ?? 0) > 0 ? "warn" : "neutral"}
          />
        </div>
      )}
    </Card>
  );
}
