import "./style.css";

import { useEffect, useState } from "react";
import type { OptionView, PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatusPill } from "@crawler-media/plugin-ui-kit";

export default function SiteStatisticConfig({ host, config }: PluginSurfaceProps) {
  const [sites, setSites] = useState<OptionView[]>([]);
  const [saving, setSaving] = useState(false);
  const [status, setStatus] = useState<{ tone: "ok" | "danger"; text: string } | null>(null);

  const values = (config?.values ?? {}) as Record<string, unknown>;
  const editable = Boolean(config?.editable);

  const dashboardType = String(values.dashboard_type ?? "today");
  const notifyType = String(values.notify_type ?? "");
  const tzOffset = Number(values.timezone_offset_minutes ?? 480);
  const retainDays = Number(values.retain_days ?? 30);
  const selectedSites = Array.isArray(values.site_ids)
    ? values.site_ids.map((v) => String(v))
    : [];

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

  const update = (patch: Record<string, unknown>) => {
    if (!config) return;
    setStatus(null);
    config.onDraftChange({ ...values, ...patch });
  };

  const toggleSite = (siteId: string) => {
    const next = selectedSites.includes(siteId)
      ? selectedSites.filter((id) => id !== siteId)
      : [...selectedSites, siteId];
    update({ site_ids: next });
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
              disabled={!editable}
              onChange={(e) => update({ dashboard_type: e.target.value })}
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
              disabled={!editable}
              onChange={(e) => update({ notify_type: e.target.value })}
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
              value={Number.isFinite(tzOffset) ? tzOffset : 480}
              disabled={!editable}
              onChange={(e) => update({ timezone_offset_minutes: Number(e.target.value) })}
            />
          </label>
          <label style={{ display: "flex", flexDirection: "column", gap: 6, fontSize: 13 }}>
            <span>历史快照保留天数（7~90）</span>
            <input
              type="number"
              min={7}
              max={90}
              value={Number.isFinite(retainDays) ? retainDays : 30}
              disabled={!editable}
              onChange={(e) => update({ retain_days: Number(e.target.value) })}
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
                    disabled={!editable}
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
