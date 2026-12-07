import "./style.css";

import { useEffect, useState } from "react";
import type { OptionView, PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, FormField } from "@crawler-media/plugin-ui-kit";

function normalizeSites(raw: unknown): string[] {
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

export default function CheckinConfig({ host, config }: PluginSurfaceProps) {
  const [sites, setSites] = useState<OptionView[]>([]);
  const [intervalSecs, setIntervalSecs] = useState<number>(() =>
    Number(config?.values?.interval_secs ?? 86400),
  );
  const [siteId, setSiteId] = useState<string>(() =>
    String(config?.values?.site_id ?? ""),
  );
  const [selectedSites, setSelectedSites] = useState<string[]>(() =>
    normalizeSites(config?.values?.sites),
  );
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setIntervalSecs(Number(config?.values?.interval_secs ?? 86400));
    setSiteId(String(config?.values?.site_id ?? ""));
    setSelectedSites(normalizeSites(config?.values?.sites));
  }, [config?.values?.interval_secs, config?.values?.site_id, config?.values?.sites]);

  useEffect(() => {
    let cancelled = false;
    host.catalogs
      .list("sites", { limit: 100 })
      .then((res) => {
        if (!cancelled) setSites(res.items);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [host]);

  const editable = config?.editable !== false;

  const siteOptions: OptionView[] = [...sites];
  for (const sid of selectedSites) {
    if (!siteOptions.some((s) => s.id === sid)) {
      siteOptions.push({ id: sid, name: `${sid} (已失效)`, capabilities: [] });
    }
  }

  function buildPayload(nextInterval: number, nextSite: string, nextSites: string[]): Record<string, unknown> {
    const next: Record<string, unknown> = {
      interval_secs: nextInterval,
      sites: nextSites,
    };
    const trimmedSite = nextSite.trim();
    if (trimmedSite) next.site_id = trimmedSite;
    return next;
  }

  function emitDraft(nextInterval: number, nextSite: string, nextSites: string[]) {
    config?.onDraftChange(buildPayload(nextInterval, nextSite, nextSites));
  }

  async function handleSave() {
    if (!config) return;
    setError(null);
    if (!Number.isInteger(intervalSecs) || intervalSecs < 3600 || intervalSecs > 86400) {
      setError("签到调度周期必须在 3600 至 86400 秒之间。");
      return;
    }
    setSaving(true);
    try {
      await config.save(buildPayload(intervalSecs, siteId, selectedSites));
    } catch (err) {
      setError((err as Error).message || "保存配置失败");
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="cm-checkin-shell">
      <Card
        title="站点自动签到设置 (cm.checkin)"
        description="设置每日自动签到的巡检间隔与目标站点范围（支持 HTTP 与真实浏览器 CDP 签到）。"
      >
        <div className="cm-checkin-shell">
          <FormField
            label="巡检周期（秒）"
            htmlFor="checkin-interval"
            description="允许范围：3600 ~ 86400（默认 86400 即每 24 小时一次）；保存后自动同步定时签到调度间隔。"
            error={error ?? undefined}
          >
            <input
              id="checkin-interval"
              type="number"
              min={3600}
              max={86400}
              disabled={!editable || saving}
              value={intervalSecs}
              onChange={(e) => {
                const v = Number(e.target.value);
                setIntervalSecs(v);
                emitDraft(v, siteId, selectedSites);
              }}
              className="cm-checkin-input"
            />
          </FormField>

          <FormField
            label="单站限定目标（可选）"
            description="选定后自动签到任务将仅对该站点执行（忽略下方多选列表）；留空时按多选列表或全部已启用站点执行。"
            htmlFor="checkin-default-site"
          >
            <select
              id="checkin-default-site"
              disabled={!editable || saving}
              value={siteId}
              onChange={(e) => {
                const v = e.target.value;
                setSiteId(v);
                emitDraft(intervalSecs, v, selectedSites);
              }}
              className="cm-checkin-select"
            >
              <option value="">不限定单站（按多选列表或全部已启用站点）</option>
              {siteId.trim().length > 0 && !sites.some((s) => s.id === siteId) && (
                <option value={siteId}>{`${siteId} (已失效)`}</option>
              )}
              {sites.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>
              ))}
            </select>
          </FormField>

          <FormField
            label="限定参与签到的站点（不勾选则遍历全部已启用站点）"
          >
            <div className="cm-checkin-controls">
              {siteOptions.length === 0 ? (
                <span>暂无已接入站点</span>
              ) : (
                siteOptions.map((site) => {
                  const checked = selectedSites.includes(site.id);
                  return (
                    <label key={site.id} className="cm-checkin-chip">
                      <input
                        type="checkbox"
                        disabled={!editable || saving}
                        checked={checked}
                        onChange={() => {
                          const nextSites = checked
                            ? selectedSites.filter((id) => id !== site.id)
                            : [...selectedSites, site.id];
                          setSelectedSites(nextSites);
                          emitDraft(intervalSecs, siteId, nextSites);
                        }}
                      />
                      <span>{site.name}</span>
                    </label>
                  );
                })
              )}
            </div>
          </FormField>

          <ActionBar
            align="end"
            items={[
              {
                id: "save",
                label: "保存签到设置",
                tone: "primary",
                disabled: !editable,
                loading: saving,
                onClick: () => void handleSave(),
              },
            ]}
          />
        </div>
      </Card>
    </div>
  );
}
