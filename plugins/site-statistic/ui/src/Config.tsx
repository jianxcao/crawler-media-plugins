import "./style.css";

import { useEffect, useState } from "react";
import type { OptionView, PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatusPill } from "@crawler-media/plugin-ui-kit";

function normalizeIds(raw: unknown): string[] {
  if (!Array.isArray(raw)) return [];
  const seen = new Set<string>();
  const out: string[] = [];
  for (const item of raw) {
    const trimmed = String(item ?? "").trim();
    if (trimmed && !seen.has(trimmed)) {
      seen.add(trimmed);
      out.push(trimmed);
    }
  }
  return out;
}

function normalizeDashboardType(raw: unknown): "today" | "total" | "all" {
  return raw === "total" || raw === "all" ? raw : "today";
}

function normalizeNotifyType(raw: unknown): "" | "inc" | "all" {
  return raw === "inc" || raw === "all" ? raw : "";
}

export default function SiteStatisticConfig({ host, config }: PluginSurfaceProps) {
  const [sites, setSites] = useState<OptionView[]>([]);
  const [dashboardType, setDashboardType] = useState<"today" | "total" | "all">(() =>
    normalizeDashboardType(config?.values?.dashboard_type),
  );
  const [notifyType, setNotifyType] = useState<"" | "inc" | "all">(() =>
    normalizeNotifyType(config?.values?.notify_type),
  );
  const [tzOffset, setTzOffset] = useState<number>(() =>
    Number.isFinite(Number(config?.values?.timezone_offset_minutes))
      ? Number(config?.values?.timezone_offset_minutes)
      : 480,
  );
  const [retainDays, setRetainDays] = useState<number>(() =>
    Number.isFinite(Number(config?.values?.retain_days))
      ? Number(config?.values?.retain_days)
      : 30,
  );
  const [selectedSites, setSelectedSites] = useState<string[]>(() =>
    normalizeIds(config?.values?.site_ids),
  );
  const [saving, setSaving] = useState(false);
  const [status, setStatus] = useState<{ tone: "ok" | "danger"; text: string } | null>(null);

  useEffect(() => {
    setDashboardType(normalizeDashboardType(config?.values?.dashboard_type));
    setNotifyType(normalizeNotifyType(config?.values?.notify_type));
    setTzOffset(
      Number.isFinite(Number(config?.values?.timezone_offset_minutes))
        ? Number(config?.values?.timezone_offset_minutes)
        : 480,
    );
    setRetainDays(
      Number.isFinite(Number(config?.values?.retain_days))
        ? Number(config?.values?.retain_days)
        : 30,
    );
    setSelectedSites(normalizeIds(config?.values?.site_ids));
  }, [
    config?.values?.dashboard_type,
    config?.values?.notify_type,
    config?.values?.timezone_offset_minutes,
    config?.values?.retain_days,
    config?.values?.site_ids,
  ]);

  useEffect(() => {
    let cancelled = false;
    host.catalogs
      .list("sites", { limit: 100 })
      .then((page) => {
        if (!cancelled) setSites(page.items);
      })
      .catch(() => {
        if (!cancelled) setSites([]);
      });
    return () => {
      cancelled = true;
    };
  }, [host]);

  const editable = config?.editable !== false;

  const buildPayload = (
    nextDash = dashboardType,
    nextNotify = notifyType,
    nextTz = tzOffset,
    nextRetain = retainDays,
    nextSites = selectedSites,
  ): Record<string, unknown> => ({
    dashboard_type: nextDash,
    notify_type: nextNotify,
    timezone_offset_minutes: Math.trunc(nextTz),
    retain_days: Math.trunc(nextRetain),
    site_ids: nextSites,
  });

  const emitDraft = (
    nextDash = dashboardType,
    nextNotify = notifyType,
    nextTz = tzOffset,
    nextRetain = retainDays,
    nextSites = selectedSites,
  ) => {
    setStatus(null);
    config?.onDraftChange(buildPayload(nextDash, nextNotify, nextTz, nextRetain, nextSites));
  };

  const toggleSite = (siteId: string) => {
    const next = selectedSites.includes(siteId)
      ? selectedSites.filter((id) => id !== siteId)
      : [...selectedSites, siteId];
    setSelectedSites(next);
    emitDraft(dashboardType, notifyType, tzOffset, retainDays, next);
  };

  const handleSave = async () => {
    if (!config) return;
    setStatus(null);
    if (!Number.isInteger(tzOffset) || tzOffset < -720 || tzOffset > 840) {
      setStatus({ tone: "danger", text: "时区偏移必须为 -720 至 840 之间的整数分钟" });
      return;
    }
    if (!Number.isInteger(retainDays) || retainDays < 7 || retainDays > 90) {
      setStatus({ tone: "danger", text: "历史快照保留天数必须为 7 至 90 之间的整数" });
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
      title="站点流量统计设置"
      description="配置仪表盘展示维度、快照保留天数、统计时区以及变更去重通知规则。"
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
      <div className="cm-stat-stack">
        <div className="cm-stat-grid">
          <label style={{ display: "flex", flexDirection: "column", gap: 6, fontSize: 13 }}>
            <span>仪表盘显示模式</span>
            <select
              value={dashboardType}
              disabled={!editable || saving}
              onChange={(e) => {
                const v = normalizeDashboardType(e.target.value);
                setDashboardType(v);
                emitDraft(v, notifyType, tzOffset, retainDays, selectedSites);
              }}
            >
              <option value="today">今日增量数据</option>
              <option value="total">汇总数据</option>
              <option value="all">全部数据</option>
            </select>
          </label>
          <label style={{ display: "flex", flexDirection: "column", gap: 6, fontSize: 13 }}>
            <span>数据刷新时发送通知</span>
            <select
              value={notifyType}
              disabled={!editable || saving}
              onChange={(e) => {
                const v = normalizeNotifyType(e.target.value);
                setNotifyType(v);
                emitDraft(dashboardType, v, tzOffset, retainDays, selectedSites);
              }}
            >
              <option value="">不发送</option>
              <option value="inc">今日增量数据</option>
              <option value="all">累计全量数据</option>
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
                  emitDraft(dashboardType, notifyType, v, retainDays, selectedSites);
                }
              }}
            />
          </label>
          <label style={{ display: "flex", flexDirection: "column", gap: 6, fontSize: 13 }}>
            <span>历史快照保留天数（7~90）</span>
            <input
              type="number"
              min={7}
              max={90}
              value={Number.isFinite(retainDays) ? retainDays : ""}
              disabled={!editable || saving}
              onChange={(e) => {
                const v = Number(e.target.value);
                setRetainDays(v);
                if (Number.isFinite(v)) {
                  emitDraft(dashboardType, notifyType, tzOffset, v, selectedSites);
                }
              }}
            />
          </label>
        </div>

        <div style={{ display: "flex", flexDirection: "column", gap: 6, fontSize: 13 }}>
          <span>统计站点范围（未勾选则统计全部启用站点）</span>
          {sites.length === 0 ? (
            <span className="cm-stat-muted">暂无可选站点或正在加载...</span>
          ) : (
            <div style={{ display: "flex", flexWrap: "wrap", gap: 10 }}>
              {sites.map((site) => (
                <label
                  key={site.id}
                  style={{ display: "inline-flex", alignItems: "center", gap: 6, cursor: "pointer" }}
                >
                  <input
                    type="checkbox"
                    checked={selectedSites.includes(site.id)}
                    disabled={!editable || saving}
                    onChange={() => toggleSite(site.id)}
                  />
                  <span>{site.name}</span>
                </label>
              ))}
            </div>
          )}
        </div>
      </div>
    </Card>
  );
}
