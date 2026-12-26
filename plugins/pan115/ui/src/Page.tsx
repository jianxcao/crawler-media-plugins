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
import { AuthTab } from "./components/AuthTab";
import { CloudTab } from "./components/CloudTab";
import { EventsTab } from "./components/EventsTab";
import { LogsTab } from "./components/LogsTab";
import { ShareTab } from "./components/ShareTab";
import { StrmMappingsTab } from "./components/StrmMappingsTab";
import { UploadsTab } from "./components/UploadsTab";
import { Tooltip } from "./components/Tooltip";
import {
  ActivityIcon,
  CloseIcon,
  CloudIcon,
  KeyIcon,
  RefreshIcon,
  RouteIcon,
  ShareIcon,
  TerminalIcon,
  UploadIcon,
} from "./icons";

type TabId = "cloud" | "mappings" | "auth" | "share" | "uploads" | "events" | "logs";

export default function Pan115Page({ host }: PluginSurfaceProps) {
  const [tab, setTab] = useState<TabId>("cloud");
  const [initializedTab, setInitializedTab] = useState(false);
  const [overview, setOverview] = useState<OverviewResponse | null>(null);
  const [space, setSpace] = useState<SpaceInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [draftFromCloud, setDraftFromCloud] = useState<{ cid: string; cloudDir: string } | null>(
    null,
  );

  const loadOverview = useCallback(async () => {
    try {
      const ov = await fetchOverview(host);
      setOverview(ov);
      setInitializedTab((done) => {
        if (!done) {
          setTab(ov.capabilities.can_browse ? "cloud" : "auth");
        }
        return true;
      });
      if (ov.capabilities.can_browse) {
        fetchCloudSpace(host)
          .then(setSpace)
          .catch(() => setSpace(null));
      } else {
        setSpace(null);
      }
    } catch (err) {
      setError((err as Error).message || "无法连接 115 插件进程");
      if (!initializedTab) {
        setTab("auth");
        setInitializedTab(true);
      }
    }
  }, [host, initializedTab]);

  useEffect(() => {
    void loadOverview();
  }, [loadOverview]);

  const handleCreateMappingFromDir = useCallback((cid: string, cloudDir: string) => {
    setDraftFromCloud({ cid, cloudDir });
    setTab("mappings");
  }, []);

  const hasCookie = Boolean(overview?.capabilities.has_cookie);
  const hasOpen = Boolean(overview?.capabilities.has_open_api);
  const spacePct =
    space && space.total_bytes > 0
      ? Math.min(100, Math.max(0, (space.used_bytes / space.total_bytes) * 100))
      : 0;

  const tabs: Array<{ id: TabId; label: string; icon: React.ReactNode }> = [
    { id: "cloud", label: "云盘浏览", icon: <CloudIcon width={14} height={14} /> },
    { id: "mappings", label: "STRM 映射", icon: <RouteIcon width={14} height={14} /> },
    { id: "auth", label: "账号与授权", icon: <KeyIcon width={14} height={14} /> },
    { id: "share", label: "分享与离线", icon: <ShareIcon width={14} height={14} /> },
    { id: "uploads", label: "上传队列", icon: <UploadIcon width={14} height={14} /> },
    { id: "events", label: "签到与事件", icon: <ActivityIcon width={14} height={14} /> },
    { id: "logs", label: "运行日志", icon: <TerminalIcon width={14} height={14} /> },
  ];

  return (
    <div className="cm-p115-root cm-p115-stack">
      <div className="cm-p115-kpi-strip">
        <div className="cm-p115-kpi">
          <div className="cm-p115-kpi__label">
            <span>双通道状态</span>
            <span
              className="cm-p115-dot"
              data-tone={hasCookie && hasOpen ? "ok" : hasCookie || hasOpen ? "info" : "warn"}
            />
          </div>
          <div className="cm-p115-kpi__value">
            {hasCookie && hasOpen
              ? "双通道就绪"
              : hasOpen
                ? "仅 OpenAPI"
                : hasCookie
                  ? "仅 Cookie"
                  : "待授权"}
          </div>
          <div className="cm-p115-kpi__hint">
            {hasCookie && hasOpen
              ? "Cookie · OpenAPI 已连"
              : `Cookie ${hasCookie ? "已连" : "未配"} · OpenAPI ${hasOpen ? "已授" : "未配"}`}
          </div>
        </div>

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
              ? `共 ${formatBytes(space.total_bytes)} · 剩余 ${formatBytes(space.remain_bytes)}`
              : "连接后显示容量"}
          </div>
        </div>

        <div className="cm-p115-kpi">
          <div className="cm-p115-kpi__label">
            <span>本地目录缓存</span>
          </div>
          <div className="cm-p115-kpi__value">
            {overview ? overview.stats.catalog_entries.toLocaleString("zh-CN") : "—"}
          </div>
          <div className="cm-p115-kpi__hint">
            STRM 映射规则 {overview?.config.strm_mappings.length ?? 0} 条
          </div>
        </div>

        <div className="cm-p115-kpi">
          <div className="cm-p115-kpi__label">
            <span>最近签到</span>
            <Tooltip content="刷新总览状态">
              <button
                type="button"
                className="cm-p115-icon-btn"
                style={{ width: 20, height: 20 }}
                aria-label="刷新总览"
                onClick={() => void loadOverview()}
              >
                <RefreshIcon width={12} height={12} />
              </button>
            </Tooltip>
          </div>
          <div className="cm-p115-kpi__value">
            {overview?.stats.last_checkin?.status === "signed"
              ? "已签到"
              : overview?.stats.last_checkin?.status === "already_signed"
                ? "今日已签"
                : overview?.stats.last_checkin?.status || "未记录"}
          </div>
          <div className="cm-p115-kpi__hint">
            {overview?.stats.last_checkin?.day_key || `事件游标 #${overview?.stats.life_event_cursor ?? 0}`}
          </div>
        </div>
      </div>

      {error ? (
        <div className="cm-p115-banner" data-tone="danger" role="alert">
          <span>{error}</span>
          <button
            type="button"
            className="cm-p115-icon-btn"
            style={{ width: 22, height: 22 }}
            aria-label="关闭错误提示"
            onClick={() => setError(null)}
          >
            <CloseIcon width={13} height={13} />
          </button>
        </div>
      ) : null}

      {message ? (
        <div className="cm-p115-banner" data-tone="ok" role="status">
          <span>{message}</span>
          <button
            type="button"
            className="cm-p115-icon-btn"
            style={{ width: 22, height: 22 }}
            aria-label="关闭提示"
            onClick={() => setMessage(null)}
          >
            <CloseIcon width={13} height={13} />
          </button>
        </div>
      ) : null}

      <div className="cm-p115-between">
        <div className="cm-p115-tabs" role="tablist" aria-label="115 工作台分区">
          {tabs.map((item) => (
            <button
              key={item.id}
              type="button"
              role="tab"
              aria-selected={tab === item.id}
              className="cm-p115-tab"
              data-active={tab === item.id ? "true" : "false"}
              onClick={() => {
                setTab(item.id);
                setError(null);
              }}
            >
              {item.icon}
              <span>{item.label}</span>
            </button>
          ))}
        </div>
        {overview ? (
          <span className="cm-p115-faint cm-p115-mono cm-p115-version-tag">v{overview.version}</span>
        ) : null}
      </div>

      {tab === "cloud" ? (
        <CloudTab
          host={host}
          overview={overview}
          onCreateMappingFromDir={handleCreateMappingFromDir}
          onError={setError}
          onMessage={setMessage}
        />
      ) : null}
      {tab === "mappings" ? (
        <StrmMappingsTab
          host={host}
          overview={overview}
          draftFromCloud={draftFromCloud}
          onDraftConsumed={() => setDraftFromCloud(null)}
          onChanged={loadOverview}
          onError={setError}
          onMessage={setMessage}
        />
      ) : null}
      {tab === "auth" ? (
        <AuthTab
          host={host}
          overview={overview}
          onChanged={loadOverview}
          onError={setError}
          onMessage={setMessage}
        />
      ) : null}
      {tab === "share" ? (
        <ShareTab host={host} overview={overview} onError={setError} onMessage={setMessage} />
      ) : null}
      {tab === "uploads" ? <UploadsTab host={host} /> : null}
      {tab === "events" ? (
        <EventsTab
          host={host}
          overview={overview}
          onChanged={loadOverview}
          onError={setError}
          onMessage={setMessage}
        />
      ) : null}
      {tab === "logs" ? (
        <LogsTab host={host} onError={setError} onMessage={setMessage} />
      ) : null}
    </div>
  );
}
