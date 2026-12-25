import "./style.css";

import { useEffect, useState } from "react";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatusPill } from "@crawler-media/plugin-ui-kit";

function normalizeSubtypes(raw: unknown): Array<"tv" | "movie"> {
  if (!Array.isArray(raw)) return ["tv", "movie"];
  const out: Array<"tv" | "movie"> = [];
  for (const item of raw) {
    if ((item === "tv" || item === "movie") && !out.includes(item)) {
      out.push(item);
    }
  }
  return out.length > 0 ? out : ["tv", "movie"];
}

export default function SubscribeReminderConfig({ config }: PluginSurfaceProps) {
  const [notifyHour, setNotifyHour] = useState<number>(() =>
    Number.isFinite(Number(config?.values?.notify_hour)) ? Number(config?.values?.notify_hour) : 9,
  );
  const [tzOffset, setTzOffset] = useState<number>(() =>
    Number.isFinite(Number(config?.values?.timezone_offset_minutes))
      ? Number(config?.values?.timezone_offset_minutes)
      : 480,
  );
  const [upcomingDays, setUpcomingDays] = useState<number>(() =>
    Number.isFinite(Number(config?.values?.upcoming_days))
      ? Number(config?.values?.upcoming_days)
      : 7,
  );
  const [includePaused, setIncludePaused] = useState<boolean>(() =>
    Boolean(config?.values?.include_paused ?? false),
  );
  const [notifyEnabled, setNotifyEnabled] = useState<boolean>(
    () => config?.values?.notify_enabled !== false,
  );
  const [subtypes, setSubtypes] = useState<Array<"tv" | "movie">>(() =>
    normalizeSubtypes(config?.values?.subtypes),
  );
  const [saving, setSaving] = useState(false);
  const [status, setStatus] = useState<{ tone: "ok" | "danger"; text: string } | null>(null);

  useEffect(() => {
    setNotifyHour(
      Number.isFinite(Number(config?.values?.notify_hour)) ? Number(config?.values?.notify_hour) : 9,
    );
    setTzOffset(
      Number.isFinite(Number(config?.values?.timezone_offset_minutes))
        ? Number(config?.values?.timezone_offset_minutes)
        : 480,
    );
    setUpcomingDays(
      Number.isFinite(Number(config?.values?.upcoming_days))
        ? Number(config?.values?.upcoming_days)
        : 7,
    );
    setIncludePaused(Boolean(config?.values?.include_paused ?? false));
    setNotifyEnabled(config?.values?.notify_enabled !== false);
    setSubtypes(normalizeSubtypes(config?.values?.subtypes));
  }, [
    config?.values?.notify_hour,
    config?.values?.timezone_offset_minutes,
    config?.values?.upcoming_days,
    config?.values?.include_paused,
    config?.values?.notify_enabled,
    config?.values?.subtypes,
  ]);

  const editable = config?.editable !== false;

  const buildPayload = (
    nextHour = notifyHour,
    nextTz = tzOffset,
    nextDays = upcomingDays,
    nextSubtypes = subtypes,
    nextPaused = includePaused,
    nextEnabled = notifyEnabled,
  ): Record<string, unknown> => ({
    notify_hour: Math.trunc(nextHour),
    timezone_offset_minutes: Math.trunc(nextTz),
    upcoming_days: Math.trunc(nextDays),
    subtypes: nextSubtypes,
    include_paused: nextPaused,
    notify_enabled: nextEnabled,
  });

  const emitDraft = (
    nextHour = notifyHour,
    nextTz = tzOffset,
    nextDays = upcomingDays,
    nextSubtypes = subtypes,
    nextPaused = includePaused,
    nextEnabled = notifyEnabled,
  ) => {
    setStatus(null);
    config?.onDraftChange(
      buildPayload(nextHour, nextTz, nextDays, nextSubtypes, nextPaused, nextEnabled),
    );
  };

  const toggleSubtype = (kind: "tv" | "movie") => {
    const next = subtypes.includes(kind)
      ? subtypes.filter((s) => s !== kind)
      : [...subtypes, kind];
    const safe: Array<"tv" | "movie"> = next.length > 0 ? next : [kind];
    setSubtypes(safe);
    emitDraft(notifyHour, tzOffset, upcomingDays, safe, includePaused, notifyEnabled);
  };

  const handleSave = async () => {
    if (!config) return;
    setStatus(null);
    if (!Number.isInteger(notifyHour) || notifyHour < 0 || notifyHour > 23) {
      setStatus({ tone: "danger", text: "每日推送小时必须为 0 至 23 之间的整数" });
      return;
    }
    if (!Number.isInteger(tzOffset) || tzOffset < -720 || tzOffset > 840) {
      setStatus({ tone: "danger", text: "时区偏移必须为 -720 至 840 之间的整数分钟" });
      return;
    }
    if (!Number.isInteger(upcomingDays) || upcomingDays < 1 || upcomingDays > 14) {
      setStatus({ tone: "danger", text: "未来排期天数必须为 1 至 14 之间的整数" });
      return;
    }
    setSaving(true);
    try {
      await config.save(buildPayload());
      setStatus({ tone: "ok", text: "设置已保存" });
    } catch (err) {
      setStatus({ tone: "danger", text: (err as Error).message || "保存失败" });
    } finally {
      setSaving(false);
    }
  };

  return (
    <Card
      title="每日订阅更新提醒设置"
      description="配置每日推送时间、提醒类型及未来排期天数；插件通过宿主 Catalog 读取 TMDB 播映日期，无需填写 API Key。"
      actions={status ? <StatusPill label={status.text} tone={status.tone} /> : undefined}
      footer={
        <ActionBar
          align="end"
          items={[
            {
              id: "save",
              label: saving ? "保存中..." : "保存设置",
              tone: "primary",
              disabled: !editable || saving,
              onClick: () => void handleSave(),
            },
          ]}
        />
      }
    >
      <div className="cm-sr-stack">
        <div className="cm-sr-grid">
          <label style={{ display: "flex", flexDirection: "column", gap: 6, fontSize: 13 }}>
            <span>每日推送小时</span>
            <select
              value={Number.isFinite(notifyHour) ? notifyHour : 9}
              disabled={!editable || saving}
              onChange={(e) => {
                const v = Number(e.target.value);
                setNotifyHour(v);
                emitDraft(v, tzOffset, upcomingDays, subtypes, includePaused, notifyEnabled);
              }}
            >
              {Array.from({ length: 24 }, (_, h) => (
                <option key={h} value={h}>
                  {String(h).padStart(2, "0")}:00
                </option>
              ))}
            </select>
          </label>
          <label style={{ display: "flex", flexDirection: "column", gap: 6, fontSize: 13 }}>
            <span>时区偏移（分钟）</span>
            <input
              type="number"
              min={-720}
              max={840}
              step={30}
              value={Number.isFinite(tzOffset) ? tzOffset : ""}
              disabled={!editable || saving}
              onChange={(e) => {
                const v = Number(e.target.value);
                setTzOffset(v);
                if (Number.isFinite(v)) {
                  emitDraft(notifyHour, v, upcomingDays, subtypes, includePaused, notifyEnabled);
                }
              }}
            />
          </label>
          <label style={{ display: "flex", flexDirection: "column", gap: 6, fontSize: 13 }}>
            <span>未来排期天数（1~14）</span>
            <input
              type="number"
              min={1}
              max={14}
              value={Number.isFinite(upcomingDays) ? upcomingDays : ""}
              disabled={!editable || saving}
              onChange={(e) => {
                const v = Number(e.target.value);
                setUpcomingDays(v);
                if (Number.isFinite(v)) {
                  emitDraft(notifyHour, tzOffset, v, subtypes, includePaused, notifyEnabled);
                }
              }}
            />
          </label>
        </div>

        <div style={{ display: "flex", flexWrap: "wrap", gap: 18, fontSize: 13 }}>
          <label style={{ display: "inline-flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
            <input
              type="checkbox"
              checked={subtypes.includes("tv")}
              disabled={!editable || saving}
              onChange={() => toggleSubtype("tv")}
            />
            <span>提醒电视剧更新</span>
          </label>
          <label style={{ display: "inline-flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
            <input
              type="checkbox"
              checked={subtypes.includes("movie")}
              disabled={!editable || saving}
              onChange={() => toggleSubtype("movie")}
            />
            <span>提醒电影上映</span>
          </label>
          <label style={{ display: "inline-flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
            <input
              type="checkbox"
              checked={notifyEnabled}
              disabled={!editable || saving}
              onChange={(e) => {
                const v = e.target.checked;
                setNotifyEnabled(v);
                emitDraft(notifyHour, tzOffset, upcomingDays, subtypes, includePaused, v);
              }}
            />
            <span>启用每日自动推送通知</span>
          </label>
          <label style={{ display: "inline-flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
            <input
              type="checkbox"
              checked={includePaused}
              disabled={!editable || saving}
              onChange={(e) => {
                const v = e.target.checked;
                setIncludePaused(v);
                emitDraft(notifyHour, tzOffset, upcomingDays, subtypes, v, notifyEnabled);
              }}
            />
            <span>包含已暂停订阅</span>
          </label>
        </div>
      </div>
    </Card>
  );
}
