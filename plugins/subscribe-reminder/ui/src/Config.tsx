import "./style.css";

import { useState } from "react";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatusPill } from "@crawler-media/plugin-ui-kit";

export default function SubscribeReminderConfig({ config }: PluginSurfaceProps) {
  const [saving, setSaving] = useState(false);
  const [status, setStatus] = useState<{ tone: "ok" | "danger"; text: string } | null>(null);

  const values = (config?.values ?? {}) as Record<string, unknown>;
  const editable = Boolean(config?.editable);

  const notifyHour = Number(values.notify_hour ?? 9);
  const tzOffset = Number(values.timezone_offset_minutes ?? 480);
  const upcomingDays = Number(values.upcoming_days ?? 7);
  const includePaused = Boolean(values.include_paused ?? false);
  const notifyEnabled = values.notify_enabled !== false;
  const subtypes = Array.isArray(values.subtypes)
    ? values.subtypes.map((v) => String(v))
    : ["tv", "movie"];

  const update = (patch: Record<string, unknown>) => {
    if (!config) return;
    setStatus(null);
    config.onDraftChange({ ...values, ...patch });
  };

  const toggleSubtype = (kind: "tv" | "movie") => {
    const next = subtypes.includes(kind)
      ? subtypes.filter((s) => s !== kind)
      : [...subtypes, kind];
    update({ subtypes: next.length > 0 ? next : [kind] });
  };

  const handleSave = async () => {
    if (!config) return;
    setSaving(true);
    setStatus(null);
    try {
      await config.save(values);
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
              disabled={!editable}
              onChange={(e) => update({ notify_hour: Number(e.target.value) })}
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
              value={Number.isFinite(tzOffset) ? tzOffset : 480}
              disabled={!editable}
              onChange={(e) => update({ timezone_offset_minutes: Number(e.target.value) })}
            />
          </label>
          <label style={{ display: "flex", flexDirection: "column", gap: 6, fontSize: 13 }}>
            <span>未来排期天数（1~14）</span>
            <input
              type="number"
              min={1}
              max={14}
              value={Number.isFinite(upcomingDays) ? upcomingDays : 7}
              disabled={!editable}
              onChange={(e) => update({ upcoming_days: Number(e.target.value) })}
            />
          </label>
        </div>

        <div style={{ display: "flex", flexWrap: "wrap", gap: 18, fontSize: 13 }}>
          <label style={{ display: "inline-flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
            <input
              type="checkbox"
              checked={subtypes.includes("tv")}
              disabled={!editable}
              onChange={() => toggleSubtype("tv")}
            />
            <span>提醒电视剧更新</span>
          </label>
          <label style={{ display: "inline-flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
            <input
              type="checkbox"
              checked={subtypes.includes("movie")}
              disabled={!editable}
              onChange={() => toggleSubtype("movie")}
            />
            <span>提醒电影上映</span>
          </label>
          <label style={{ display: "inline-flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
            <input
              type="checkbox"
              checked={notifyEnabled}
              disabled={!editable}
              onChange={(e) => update({ notify_enabled: e.target.checked })}
            />
            <span>启用每日自动推送通知</span>
          </label>
          <label style={{ display: "inline-flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
            <input
              type="checkbox"
              checked={includePaused}
              disabled={!editable}
              onChange={(e) => update({ include_paused: e.target.checked })}
            />
            <span>包含已暂停订阅</span>
          </label>
        </div>
      </div>
    </Card>
  );
}
