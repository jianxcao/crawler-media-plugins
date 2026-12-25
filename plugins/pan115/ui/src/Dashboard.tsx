import "./style.css";

import { useCallback, useEffect, useState } from "react";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";

import {
  type OverviewResponse,
  type SpaceInfo,
  fetchCloudSpace,
  fetchOverview,
  formatBytes,
} from "./api";
import { CloudIcon, RefreshIcon } from "./icons";
import { formatTs } from "./api";

export default function Pan115Dashboard({ host }: PluginSurfaceProps) {
  const [data, setData] = useState<OverviewResponse | null>(null);
  const [space, setSpace] = useState<SpaceInfo | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setError(null);
    try {
      const ov = await fetchOverview(host);
      setData(ov);
      if (ov.capabilities.can_browse) {
        fetchCloudSpace(host)
          .then(setSpace)
          .catch(() => setSpace(null));
      } else {
        setSpace(null);
      }
    } catch (err) {
      setError((err as Error).message || "无法连接 115 插件进程");
    }
  }, [host]);

  useEffect(() => {
    void load();
  }, [load]);

  const hasCookie = Boolean(data?.capabilities.has_cookie);
  const hasOpen = Boolean(data?.capabilities.has_open_api);
  const spacePct =
    space && space.total_bytes > 0
      ? Math.min(100, Math.max(0, (space.used_bytes / space.total_bytes) * 100))
      : 0;

  return (
    <section className="cm-p115-root cm-p115-panel">
      <div className="cm-p115-panel__head">
        <div>
          <h3 className="cm-p115-panel__title">
            <CloudIcon />
            115 网盘 STRM
          </h3>
          <p className="cm-p115-panel__desc">
            独立进程 · Cookie + Open API 统一驱动 · 本地目录缓存优先
          </p>
        </div>
        <div className="cm-p115-row">
          {data ? (
            <span
              className="cm-p115-pill"
              data-tone={hasCookie && hasOpen ? "ok" : hasCookie || hasOpen ? "info" : "warn"}
            >
              <span
                className="cm-p115-dot"
                data-tone={hasCookie && hasOpen ? "ok" : hasCookie || hasOpen ? "info" : "warn"}
              />
              {hasCookie && hasOpen
                ? "双通道就绪"
                : hasOpen
                  ? "仅 OpenAPI"
                  : hasCookie
                    ? "仅 Cookie"
                    : "待授权"}
            </span>
          ) : null}
          <button
            type="button"
            className="cm-p115-btn cm-p115-btn--sm"
            onClick={() => void load()}
          >
            <RefreshIcon width={13} height={13} />
            刷新
          </button>
        </div>
      </div>

      {error ? (
        <div className="cm-p115-banner" data-tone="danger">
          <span>{error}</span>
        </div>
      ) : data ? (
        <div className="cm-p115-kpi-strip">
          <div className="cm-p115-kpi">
            <div className="cm-p115-kpi__label">
              <span>网盘空间</span>
              {space?.vip ? <span className="cm-p115-pill" data-tone="ok">VIP</span> : null}
            </div>
            <div className="cm-p115-kpi__value">
              {space && space.total_bytes > 0 ? formatBytes(space.used_bytes) : "—"}
            </div>
            <div className="cm-p115-progress">
              <div
                className="cm-p115-progress__bar"
                data-tone={spacePct > 90 ? "warn" : "info"}
                style={{ width: `${spacePct}%` }}
              />
            </div>
            <div className="cm-p115-kpi__hint">
              {space && space.total_bytes > 0
                ? `总容量 ${formatBytes(space.total_bytes)}`
                : "连接后显示"}
            </div>
          </div>

          <div className="cm-p115-kpi">
            <div className="cm-p115-kpi__label">目录缓存条目</div>
            <div className="cm-p115-kpi__value">
              {data.stats.catalog_entries.toLocaleString("zh-CN")}
            </div>
            <div className="cm-p115-kpi__hint">
              映射规则 {data.config.strm_mappings.length} 条
            </div>
          </div>

          <div className="cm-p115-kpi">
            <div className="cm-p115-kpi__label">最近签到</div>
            <div className="cm-p115-kpi__value">
              {data.stats.last_checkin?.status === "signed"
                ? "已签到"
                : data.stats.last_checkin?.status === "already_signed"
                  ? "今日已签"
                  : data.stats.last_checkin?.status || "未记录"}
            </div>
            <div className="cm-p115-kpi__hint">{data.stats.last_checkin?.day_key || "—"}</div>
          </div>

          <div className="cm-p115-kpi">
            <div className="cm-p115-kpi__label">
              {data.runtime_mode === "host" && data.stats.pending_actions > 0
                ? "事件游标 / 待确认"
                : "生活事件游标"}
            </div>
            <div className="cm-p115-kpi__value">#{data.stats.life_event_cursor}</div>
            <div className="cm-p115-kpi__hint">
              {data.runtime_mode === "host" && data.stats.pending_actions > 0
                ? `待确认动作 ${data.stats.pending_actions}`
                : data.stats.life_event_last_poll_at > 0
                  ? `上次轮询 ${formatTs(data.stats.life_event_last_poll_at)}`
                  : "尚未轮询"}
            </div>
          </div>
        </div>
      ) : (
        <div className="cm-p115-muted">加载中...</div>
      )}
    </section>
  );
}
