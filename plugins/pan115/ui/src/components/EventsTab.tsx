import { useCallback, useEffect, useState } from "react";
import type { PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

import {
  type CheckInRecord,
  type LifeEventItem,
  type OverviewResponse,
  disableLifeEvents,
  enableLifeEvents,
  fetchCheckinStatus,
  fetchLifeEventsList,
  fetchLifeEventsStatus,
  formatTs,
  lifeEventLabel,
  pollLifeEvents,
  runCheckinNow,
} from "../api";
import { ActivityIcon, CalendarIcon, CheckIcon, RefreshIcon } from "../icons";

interface EventsTabProps {
  host: PluginHostSDK;
  overview: OverviewResponse | null;
  onChanged: () => Promise<void>;
  onError: (msg: string | null) => void;
  onMessage: (msg: string | null) => void;
}

export function EventsTab({ host, overview, onChanged, onError, onMessage }: EventsTabProps) {
  const [checkinHistory, setCheckinHistory] = useState<CheckInRecord[]>([]);
  const [checkinLatest, setCheckinLatest] = useState<CheckInRecord | null>(null);
  const [events, setEvents] = useState<LifeEventItem[]>([]);
  const [cursor, setCursor] = useState(0);
  const [lastPollAt, setLastPollAt] = useState(0);
  const [lifeEnabled, setLifeEnabled] = useState(false);
  const [pollIntervalSecs, setPollIntervalSecs] = useState(60);
  const [busy, setBusy] = useState<string | null>(null);

  const loadAll = useCallback(async () => {
    try {
      const [ci, ls, el] = await Promise.all([
        fetchCheckinStatus(host),
        fetchLifeEventsStatus(host),
        fetchLifeEventsList(host),
      ]);
      setCheckinLatest(ci.latest);
      setCheckinHistory(ci.history);
      setCursor(ls.last_event_id);
      setLastPollAt(ls.last_poll_at);
      setLifeEnabled(Boolean(ls.config?.enabled));
      setPollIntervalSecs(ls.config?.poll_interval_secs || 60);
      setEvents(el.items);
    } catch {
      // handled by parent overview error
    }
  }, [host]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  const handleCheckin = async () => {
    setBusy("checkin");
    onError(null);
    onMessage(null);
    try {
      const res = await runCheckinNow(host);
      onMessage(res.message || (res.already_signed ? "今日已签到" : "签到成功"));
      await Promise.all([loadAll(), onChanged()]);
    } catch (err) {
      onError((err as Error).message || "执行签到失败");
    } finally {
      setBusy(null);
    }
  };

  const handleToggleEvents = async () => {
    setBusy("toggle");
    onError(null);
    onMessage(null);
    try {
      if (lifeEnabled) {
        await disableLifeEvents(host);
        setLifeEnabled(false);
        onMessage("已暂停生活事件自动同步");
      } else {
        await enableLifeEvents(host);
        setLifeEnabled(true);
        onMessage("已开启 115 生活事件自动同步");
      }
      await Promise.all([loadAll(), onChanged()]);
    } catch (err) {
      onError((err as Error).message || "切换生活事件同步状态失败");
    } finally {
      setBusy(null);
    }
  };

  const handlePollEvents = async () => {
    setBusy("poll");
    onError(null);
    onMessage(null);
    try {
      const res = await pollLifeEvents(host);
      onMessage(
        `拉取 ${res.fetched} 条，新增 ${res.inserted} 条${res.triggered_strm_sync ? "，已触发映射同步" : ""}`,
      );
      await Promise.all([loadAll(), onChanged()]);
    } catch (err) {
      onError((err as Error).message || "拉取生活事件失败");
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="cm-p115-stack">
      {overview && !overview.capabilities.has_cookie ? (
        <div className="cm-p115-banner" data-tone="warn">
          <span>每日积分签到与生活事件仅支持 Cookie 通道。当前未配置 Cookie，操作已降级为只读历史。</span>
        </div>
      ) : null}

      <div className="cm-p115-two-col">
        <section className="cm-p115-panel">
          <div className="cm-p115-panel__head">
            <div>
              <h3 className="cm-p115-panel__title">
                <CalendarIcon />
                每日积分签到
              </h3>
              <p className="cm-p115-panel__desc">
                {overview?.capabilities.checkin_note || "使用移动端 / Android / TV Cookie 执行每日签到。"}
                {" · 历史记录自动保留近 1 年"}
              </p>
            </div>
            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--sm cm-p115-btn--primary"
              disabled={busy !== null || !overview?.capabilities.can_checkin}
              onClick={() => void handleCheckin()}
            >
              <CheckIcon width={14} height={14} />
              {busy === "checkin" ? "签到中..." : "立即签到"}
            </button>
          </div>

          <div className="cm-p115-preview">
            <span className="cm-p115-faint">最近一次签到</span>
            <span style={{ fontSize: 13 }}>
              {checkinLatest ? `${checkinLatest.day_key} · ${checkinLatest.status}` : "暂无记录"}
            </span>
            {checkinLatest?.message ? (
              <span className="cm-p115-muted">{checkinLatest.message}</span>
            ) : null}
          </div>

          <div className="cm-p115-table-wrap">
            <table className="cm-p115-table">
              <thead>
                <tr>
                  <th>日期</th>
                  <th>状态</th>
                  <th>信息</th>
                </tr>
              </thead>
              <tbody>
                {checkinHistory.length === 0 ? (
                  <tr>
                    <td colSpan={3}>
                      <div className="cm-p115-empty">暂无签到历史。</div>
                    </td>
                  </tr>
                ) : (
                  checkinHistory.slice(0, 10).map((row) => (
                    <tr key={row.id}>
                      <td className="cm-p115-mono">{row.day_key}</td>
                      <td>
                        <span
                          className="cm-p115-pill"
                          data-tone={row.status === "signed" || row.status === "already_signed" ? "ok" : "warn"}
                        >
                          {row.status}
                        </span>
                      </td>
                      <td className="cm-p115-muted">{row.message}</td>
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>
        </section>

        <section className="cm-p115-panel">
          <div className="cm-p115-panel__head">
            <div>
              <h3 className="cm-p115-panel__title">
                <ActivityIcon />
                生活事件增量同步
                <span className="cm-p115-pill" data-tone={lifeEnabled ? "ok" : "warn"}>
                  {lifeEnabled ? `同步中 · 每 ${pollIntervalSecs}s` : "未开启"}
                </span>
              </h3>
              <p className="cm-p115-panel__desc">
                游标 #{cursor} · 上次轮询：{formatTs(lastPollAt)} · 历史记录自动保留近 1 年
              </p>
            </div>
            <div className="cm-p115-row">
              <button
                type="button"
                className={lifeEnabled ? "cm-p115-btn cm-p115-btn--sm" : "cm-p115-btn cm-p115-btn--sm cm-p115-btn--primary"}
                disabled={busy !== null || !overview?.capabilities.can_life_events}
                onClick={() => void handleToggleEvents()}
              >
                {busy === "toggle"
                  ? "切换中..."
                  : lifeEnabled
                    ? "暂停自动同步"
                    : "开启自动同步"}
              </button>
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--sm"
                disabled={busy !== null || !overview?.capabilities.can_life_events}
                onClick={() => void handlePollEvents()}
              >
                <RefreshIcon width={14} height={14} />
                {busy === "poll" ? "拉取中..." : "立即轮询"}
              </button>
            </div>
          </div>

          <div className="cm-p115-table-wrap">
            <table className="cm-p115-table">
              <thead>
                <tr>
                  <th>事件</th>
                  <th>文件名</th>
                  <th style={{ width: 110 }}>时间</th>
                </tr>
              </thead>
              <tbody>
                {events.length === 0 ? (
                  <tr>
                    <td colSpan={3}>
                      <div className="cm-p115-empty">暂无生活事件记录。</div>
                    </td>
                  </tr>
                ) : (
                  events.slice(0, 15).map((ev) => (
                    <tr key={ev.event_id}>
                      <td>
                        <span className="cm-p115-pill" data-tone="info">
                          {lifeEventLabel(ev.event_type)}
                        </span>
                      </td>
                      <td className="cm-p115-mono">{ev.file_name || ev.file_id}</td>
                      <td className="cm-p115-mono cm-p115-muted">{formatTs(ev.update_time)}</td>
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>
        </section>
      </div>
    </div>
  );
}
