import "./style.css";

import { useEffect, useState } from "react";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatBadge, StatusPill } from "@crawler-media/plugin-ui-kit";

import { type ReminderSummary, fetchSummary, formatTitle } from "./shared";

export default function SubscribeReminderDashboard({ host }: PluginSurfaceProps) {
  const [summary, setSummary] = useState<ReminderSummary | null>(null);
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
        if (!cancelled) setError((err as Error).message || "读取今日更新失败");
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [host]);

  const pushedToday = Boolean(
    summary && summary.last_notified_date === summary.today,
  );

  return (
    <Card
      title="今日订阅更新"
      description={
        loading
          ? "正在读取更新排期..."
          : error
            ? "读取排期失败"
            : `日期：${summary?.today ?? "-"}`
      }
      actions={
        error ? (
          <StatusPill label="加载失败" tone="danger" />
        ) : summary ? (
          <StatusPill
            label={pushedToday ? "今日已推送" : "待推送"}
            tone={pushedToday ? "ok" : "neutral"}
          />
        ) : undefined
      }
      footer={
        <ActionBar
          align="end"
          items={[
            {
              id: "open-app",
              label: "打开追剧日历",
              tone: "primary",
              onClick: () => void host.navigation.open("plugin", { surface_id: "app" }),
            },
          ]}
        />
      }
    >
      {error ? (
        <p role="alert" className="cm-sr-muted">
          {error}
        </p>
      ) : (
        <div className="cm-sr-stack">
          <div className="cm-sr-grid">
            <StatBadge label="今日电视剧更新" value={summary?.today_tv.length ?? 0} />
            <StatBadge label="今日电影上映" value={summary?.today_movie.length ?? 0} />
            <StatBadge label="未来排期项" value={summary?.upcoming.length ?? 0} />
          </div>
          {summary && (summary.today_tv.length > 0 || summary.today_movie.length > 0) ? (
            <div className="cm-sr-list">
              {summary.today_tv.slice(0, 5).map((item) => (
                <button
                  key={`${item.subscribe_id}-${item.episode_label}`}
                  type="button"
                  className="cm-sr-item"
                  onClick={() => void host.media.detail({ media_id: item.media_id })}
                >
                  <span>📺 {formatTitle(item.title, item.year)}</span>
                  <StatusPill label={item.episode_label} tone="info" />
                </button>
              ))}
              {summary.today_movie.slice(0, 3).map((item) => (
                <button
                  key={item.subscribe_id}
                  type="button"
                  className="cm-sr-item"
                  onClick={() => void host.media.detail({ media_id: item.media_id })}
                >
                  <span>🎬 {formatTitle(item.title, item.year)}</span>
                  <StatusPill label="今日上映" tone="ok" />
                </button>
              ))}
            </div>
          ) : (
            !loading && <p className="cm-sr-muted">今日暂无已订阅的电视剧或电影更新。</p>
          )}
        </div>
      )}
    </Card>
  );
}
