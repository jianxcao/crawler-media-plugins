import "./style.css";

import { useCallback, useEffect, useState } from "react";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { Card, StatBadge, StatusPill } from "@crawler-media/plugin-ui-kit";

import { type OverviewResponse, fetchOverview } from "./api";

export default function Pan115Dashboard({ host }: PluginSurfaceProps) {
  const [data, setData] = useState<OverviewResponse | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setError(null);
    try {
      setData(await fetchOverview(host));
    } catch (err) {
      setError((err as Error).message || "无法连接 115 插件进程");
    }
  }, [host]);

  useEffect(() => {
    void load();
  }, [load]);

  return (
    <Card
      title="115 网盘 STRM"
      description="独立进程运行 · Cookie + Open API 统一驱动"
      actions={
        <div className="cm-p115-row">
          {data ? (
            <StatusPill
              label={
                data.capabilities.can_upload
                  ? data.capabilities.has_cookie && data.capabilities.has_open_api
                    ? "双通道就绪"
                    : data.capabilities.has_open_api
                      ? "仅 OpenAPI"
                      : "仅 Cookie"
                  : "待授权"
              }
              tone={data.capabilities.can_upload ? "ok" : "warn"}
            />
          ) : null}
          <button type="button" className="cm-p115-btn" onClick={() => void load()}>
            刷新
          </button>
        </div>
      }
    >
      {error ? (
        <div className="cm-p115-error">{error}</div>
      ) : data ? (
        <div className="cm-p115-grid">
          <StatBadge label="云盘目录缓存" value={String(data.stats.catalog_entries)} />
          <StatBadge label="待宿主确认动作" value={String(data.stats.pending_actions)} />
          <StatBadge
            label="最近签到"
            value={data.stats.last_checkin?.status ?? "未记录"}
            hint={data.stats.last_checkin?.day_key}
          />
          <StatBadge label="生活事件游标" value={String(data.stats.life_event_cursor)} />
        </div>
      ) : (
        <div className="cm-p115-muted">加载中...</div>
      )}
    </Card>
  );
}
