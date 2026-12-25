import "./style.css";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatBadge, StatusPill } from "@crawler-media/plugin-ui-kit";

import {
  type ReminderSummary,
  type UpcomingItem,
  fetchSummary,
  formatTime,
  formatTitle,
  refreshSchedule,
} from "./shared";

export default function SubscribeReminderPage({ host }: PluginSurfaceProps) {
  const [summary, setSummary] = useState<ReminderSummary | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const load = useCallback(async () => {
    setError(null);
    try {
      const data = await fetchSummary(host);
      if (mountedRef.current) setSummary(data);
    } catch (err) {
      if (mountedRef.current) setError((err as Error).message || "读取订阅排期失败");
    } finally {
      if (mountedRef.current) setLoading(false);
    }
  }, [host]);

  useEffect(() => {
    void load();
  }, [load]);

  const handleRefresh = async (sendNotify: boolean) => {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      const data = await refreshSchedule(host, sendNotify);
      if (!mountedRef.current) return;
      setSummary(data);
      if (sendNotify) {
        if (data.notify_result && !data.notify_result.sent) {
          setError(data.notify_result.reason || "排期已刷新，但未发送通知");
        } else {
          setMessage(data.notify_result?.reason || "排期已刷新并提交今日更新提醒");
        }
      } else {
        setMessage("排期已刷新");
      }
    } catch (err) {
      if (mountedRef.current) setError((err as Error).message || "刷新排期失败");
    } finally {
      if (mountedRef.current) setBusy(false);
    }
  };

  const upcomingGroups = useMemo(() => {
    const map = new Map<string, UpcomingItem[]>();
    for (const item of summary?.upcoming ?? []) {
      const arr = map.get(item.date) ?? [];
      arr.push(item);
      map.set(item.date, arr);
    }
    return Array.from(map.entries()).sort(([a], [b]) => a.localeCompare(b));
  }, [summary]);

  return (
    <div className="cm-sr-stack">
      <Card
        title="每日订阅更新提醒"
        description={
          loading
            ? "正在加载排期..."
            : `今日：${summary?.today ?? "-"} · 上次更新：${formatTime(summary?.updated_at_ms ?? 0)}`
        }
        actions={
          <ActionBar
            items={[
              {
                id: "notify",
                label: "立即推送今日提醒",
                disabled: busy,
                onClick: () => void handleRefresh(true),
              },
              {
                id: "refresh",
                label: busy ? "刷新中..." : "立即刷新排期",
                tone: "primary",
                disabled: busy,
                onClick: () => void handleRefresh(false),
              },
            ]}
          />
        }
      >
        <div className="cm-sr-stack">
          {error && <StatusPill label={error} tone="danger" />}
          {message && <StatusPill label={message} tone="ok" />}
          {summary && (
            <div className="cm-sr-grid">
              <StatBadge label="今日电视剧更新" value={summary.today_tv.length} />
              <StatBadge label="今日电影上映" value={summary.today_movie.length} />
              <StatBadge
                label={`未来 ${summary.upcoming_days} 天排期`}
                value={summary.upcoming.length}
              />
              <StatBadge
                label="最近推送日期"
                value={summary.last_notified_date ?? "尚未推送"}
                hint={
                  summary.notify_enabled
                    ? `每天 ${String(summary.notify_hour).padStart(2, "0")}:00 自动检查`
                    : "自动推送已关闭"
                }
              />
            </div>
          )}
        </div>
      </Card>

      <Card title="今日电视剧更新">
        {!summary || summary.today_tv.length === 0 ? (
          <p className="cm-sr-muted">今日暂无已订阅电视剧更新。</p>
        ) : (
          <div className="cm-sr-list">
            {summary.today_tv.map((item) => (
              <button
                key={`${item.subscribe_id}-${item.episode_label}`}
                type="button"
                className="cm-sr-item"
                onClick={() => void host.media.detail({ media_id: item.media_id })}
              >
                <div>
                  <strong>📺 {formatTitle(item.title, item.year)}</strong>
                  {item.episode_names.length > 0 && (
                    <div className="cm-sr-muted">{item.episode_names.join(" / ")}</div>
                  )}
                </div>
                <StatusPill label={item.episode_label} tone="info" />
              </button>
            ))}
          </div>
        )}
      </Card>

      <Card title="今日电影上映">
        {!summary || summary.today_movie.length === 0 ? (
          <p className="cm-sr-muted">今日暂无已订阅电影上映。</p>
        ) : (
          <div className="cm-sr-list">
            {summary.today_movie.map((item) => (
              <button
                key={item.subscribe_id}
                type="button"
                className="cm-sr-item"
                onClick={() => void host.media.detail({ media_id: item.media_id })}
              >
                <strong>🎬 {formatTitle(item.title, item.year)}</strong>
                <StatusPill label="今日上映" tone="ok" />
              </button>
            ))}
          </div>
        )}
      </Card>

      <Card title={`未来 ${summary?.upcoming_days ?? 7} 天排期`}>
        {upcomingGroups.length === 0 ? (
          <p className="cm-sr-muted">未来几天暂无已订阅剧集或电影排期。</p>
        ) : (
          <div className="cm-sr-stack">
            {upcomingGroups.map(([date, items]) => (
              <div key={date} className="cm-sr-date-group">
                <strong style={{ fontSize: 13 }}>{date}</strong>
                <div className="cm-sr-list">
                  {items.map((item) => (
                    <button
                      key={`${date}-${item.subscribe_id}-${item.label}`}
                      type="button"
                      className="cm-sr-item"
                      onClick={() => void host.media.detail({ media_id: item.media_id })}
                    >
                      <div>
                        <span>
                          {item.kind === "tv" ? "📺 " : "🎬 "}
                          {formatTitle(item.title, item.year)}
                        </span>
                        {item.detail && <div className="cm-sr-muted">{item.detail}</div>}
                      </div>
                      <StatusPill
                        label={item.label}
                        tone={item.kind === "tv" ? "info" : "ok"}
                      />
                    </button>
                  ))}
                </div>
              </div>
            ))}
          </div>
        )}
      </Card>
    </div>
  );
}
