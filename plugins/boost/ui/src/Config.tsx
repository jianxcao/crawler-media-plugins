import "./style.css";

import { useEffect, useRef, useState } from "react";
import type { OptionView, PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, FormField } from "@crawler-media/plugin-ui-kit";

import {
  type BoostDraft,
  toDraft,
  toPayload,
  validateDraft,
} from "./configModel";
import { RulesEditor } from "./RulesEditor";
import {
  ALL_CATEGORY_OPTIONS,
  CORE_CATEGORY_OPTIONS,
  FREE_MODE_OPTIONS,
  type FreeMode,
} from "./shared";

export { toDraft, toPayload };

function NumField({
  id,
  label,
  value,
  min = 0,
  max,
  disabled,
  placeholder,
  onChange,
}: {
  id: string;
  label: string;
  value: number | "";
  min?: number;
  max?: number;
  disabled: boolean;
  placeholder?: string;
  onChange: (v: number | "") => void;
}) {
  return (
    <FormField label={label} htmlFor={id}>
      <input
        id={id}
        type="number"
        step="any"
        min={min}
        max={max}
        placeholder={placeholder}
        disabled={disabled}
        value={value}
        onChange={(e) => {
          const raw = e.target.value.trim();
          if (raw === "") {
            onChange("");
            return;
          }
          const parsed = Number(raw);
          if (Number.isFinite(parsed)) {
            onChange(parsed);
          }
        }}
        className="cm-boost-input"
      />
    </FormField>
  );
}

function StrField({
  id,
  label,
  value,
  placeholder,
  disabled,
  onChange,
}: {
  id: string;
  label: string;
  value: string;
  placeholder?: string;
  disabled: boolean;
  onChange: (v: string) => void;
}) {
  return (
    <FormField label={label} htmlFor={id}>
      <input
        id={id}
        type="text"
        placeholder={placeholder}
        disabled={disabled}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="cm-boost-input"
      />
    </FormField>
  );
}

function BoolChip({
  label,
  checked,
  disabled,
  onChange,
}: {
  label: string;
  checked: boolean;
  disabled: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label className="cm-boost-chip">
      <input
        type="checkbox"
        disabled={disabled}
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
      />
      <span>{label}</span>
    </label>
  );
}

export default function BoostConfig({ host, config }: PluginSurfaceProps) {
  const [sites, setSites] = useState<OptionView[]>([]);
  const [downloaders, setDownloaders] = useState<OptionView[]>([]);
  const [draft, setDraft] = useState<BoostDraft>(() => toDraft(config?.values));
  const draftRef = useRef<BoostDraft>(draft);
  draftRef.current = draft;
  const lastEmittedPayloadRef = useRef<Readonly<Record<string, unknown>> | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (config?.values !== undefined && config.values === lastEmittedPayloadRef.current) {
      return;
    }
    lastEmittedPayloadRef.current = null;
    const synced = toDraft(config?.values);
    draftRef.current = synced;
    setDraft(synced);
  }, [config?.values]);

  useEffect(() => {
    let cancelled = false;
    Promise.all([
      host.catalogs.list("sites", { limit: 100 }).catch(() => ({ items: [] })),
      host.catalogs.list("downloaders", { limit: 100 }).catch(() => ({ items: [] })),
    ]).then(([sRes, dRes]) => {
      if (cancelled) return;
      setSites(sRes.items);
      setDownloaders(dRes.items);
    });
    return () => {
      cancelled = true;
    };
  }, [host]);

  const editable = config?.editable !== false;
  const disabled = !editable || saving;

  const siteOptions: OptionView[] = [...sites];
  for (const sid of draft.sites) {
    const trimmed = sid.trim();
    if (trimmed && !siteOptions.some((s) => s.id === trimmed)) {
      siteOptions.push({ id: trimmed, name: `${trimmed} (已失效)`, capabilities: [] });
    }
  }

  const categoryOptions = ALL_CATEGORY_OPTIONS.filter(
    (c) => CORE_CATEGORY_OPTIONS.some((core) => core.id === c.id) || draft.categories.includes(c.id),
  );

  function patch(nextPartial: Partial<BoostDraft>) {
    const next = { ...draftRef.current, ...nextPartial };
    draftRef.current = next;
    const payload = toPayload(next);
    lastEmittedPayloadRef.current = payload;
    setDraft(next);
    config?.onDraftChange(payload);
  }

  async function handleSave() {
    if (!config) return;
    setError(null);
    const validationErr = validateDraft(draftRef.current);
    if (validationErr) {
      setError(validationErr);
      return;
    }
    setSaving(true);
    try {
      await config.save(toPayload(draftRef.current));
    } catch (err) {
      setError((err as Error).message || "保存刷流配置失败");
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="cm-boost-shell">
      <Card
        title="站点范围与全局开关 (cm.boost)"
        description="选择默认参与刷流的 PT 站点、目标下载器及演练模式。"
      >
        <div className="cm-boost-shell">
          <FormField label="参与刷流的站点">
            <div className="cm-boost-row">
              {siteOptions.length === 0 ? (
                <span>暂无已接入站点</span>
              ) : (
                siteOptions.map((site) => (
                  <BoolChip
                    key={site.id}
                    label={site.name}
                    disabled={disabled}
                    checked={draft.sites.includes(site.id)}
                    onChange={(checked) =>
                      patch({
                        sites: checked
                          ? [...draft.sites, site.id]
                          : draft.sites.filter((s) => s !== site.id),
                      })
                    }
                  />
                ))
              )}
            </div>
          </FormField>

          <div className="cm-boost-grid">
            <FormField label="目标下载器" htmlFor="boost-dl">
              <select
                id="boost-dl"
                disabled={disabled}
                value={draft.downloader_id}
                onChange={(e) => patch({ downloader_id: e.target.value })}
                className="cm-boost-select"
              >
                <option value="">默认下载器</option>
                {draft.downloader_id.trim().length > 0 &&
                  !downloaders.some((d) => d.id === draft.downloader_id) && (
                    <option value={draft.downloader_id}>{`${draft.downloader_id} (已失效)`}</option>
                  )}
                {downloaders.map((d) => (
                  <option key={d.id} value={d.id}>
                    {d.name}
                  </option>
                ))}
              </select>
            </FormField>
          </div>

          <div className="cm-boost-row">
            <BoolChip
              label="模拟运行 (Dry-run)"
              checked={draft.dry_run}
              disabled={disabled}
              onChange={(v) => patch({ dry_run: v })}
            />
          </div>
        </div>
      </Card>

      <Card title="分类筛选与选种条件" description="支持按分类多选、Free 模式、做种/体积、正则与生效时段筛选候选。">
        <div className="cm-boost-shell">
          <FormField label="分类过滤（不选表示不限分类）">
            <div className="cm-boost-row">
              {categoryOptions.map((cat) => (
                <BoolChip
                  key={cat.id}
                  label={cat.label}
                  disabled={disabled}
                  checked={draft.categories.includes(cat.id)}
                  onChange={(checked) =>
                    patch({
                      categories: checked
                        ? [...draft.categories, cat.id]
                        : draft.categories.filter((c) => c !== cat.id),
                    })
                  }
                />
              ))}
            </div>
          </FormField>

          <div className="cm-boost-grid">
            <FormField label="促销模式" htmlFor="boost-free-mode">
              <select
                id="boost-free-mode"
                disabled={disabled}
                value={draft.free_mode}
                onChange={(e) => patch({ free_mode: e.target.value as FreeMode })}
                className="cm-boost-select"
              >
                {FREE_MODE_OPTIONS.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label}
                  </option>
                ))}
              </select>
            </FormField>
            <NumField id="boost-min-seeders" label="最低做种数" value={draft.min_seeders} disabled={disabled} onChange={(v) => patch({ min_seeders: v })} />
            <NumField id="boost-max-seeders" label="最高做种数" value={draft.max_seeders} disabled={disabled} onChange={(v) => patch({ max_seeders: v })} />
            <NumField id="boost-min-leechers" label="最低下载人数" value={draft.min_leechers} disabled={disabled} onChange={(v) => patch({ min_leechers: v })} />
            <NumField id="boost-min-size" label="最小体积 (GiB)" value={draft.min_size_gib} disabled={disabled} onChange={(v) => patch({ min_size_gib: v })} />
            <NumField id="boost-max-size" label="最大体积 (GiB)" value={draft.max_size_gib} disabled={disabled} onChange={(v) => patch({ max_size_gib: v })} />
            <NumField id="boost-pub-age" label="最大发布时间 (分钟)" value={draft.max_pub_age_minutes} disabled={disabled} onChange={(v) => patch({ max_pub_age_minutes: v })} />
            <NumField id="boost-target-site-ratio" label="站点目标分享率" value={draft.target_site_ratio} disabled={disabled} onChange={(v) => patch({ target_site_ratio: v })} />
            <StrField id="boost-include-regex" label="标题包含正则" value={draft.include_regex} disabled={disabled} onChange={(v) => patch({ include_regex: v })} />
            <StrField id="boost-exclude-regex" label="标题排除正则" value={draft.exclude_regex} disabled={disabled} onChange={(v) => patch({ exclude_regex: v })} />
            <StrField id="boost-active-hours" label="生效时段 (HH:MM-HH:MM)" value={draft.active_hours} placeholder="00:00-23:59" disabled={disabled} onChange={(v) => patch({ active_hours: v })} />
          </div>

          <div className="cm-boost-row">
            <BoolChip
              label="跳过 H&R"
              checked={draft.exclude_hr}
              disabled={disabled}
              onChange={(v) => patch({ exclude_hr: v })}
            />
          </div>
        </div>
      </Card>

      <Card title="空间预算、配额门禁与低水位动态淘汰" description="控制总配额预算、低水位动态淘汰目标、并发限制与全量下载门禁。">
        <div className="cm-boost-shell">
          <div className="cm-boost-grid">
            <NumField id="boost-budget" label="空间预算 (GiB)" value={draft.budget_gib} disabled={disabled} onChange={(v) => patch({ budget_gib: v })} />
            <NumField id="boost-watermark-low" label="低水位淘汰目标 (GiB)" value={draft.watermark_low_gib} disabled={disabled} onChange={(v) => patch({ watermark_low_gib: v })} />
            <NumField id="boost-min-free" label="磁盘最低保留空闲 (GiB)" value={draft.min_free_disk_gib} disabled={disabled} onChange={(v) => patch({ min_free_disk_gib: v })} />
            <NumField id="boost-max-active" label="最大活动任务数 (1-200)" value={draft.max_active} min={1} max={200} disabled={disabled} onChange={(v) => patch({ max_active: v })} />
            <NumField id="boost-max-downloading" label="最大同时下载数 (1-200)" value={draft.max_downloading} min={1} max={200} disabled={disabled} onChange={(v) => patch({ max_downloading: v })} />
            <NumField id="boost-max-hour" label="每小时最大添种 (1-100)" value={draft.max_adds_per_hour} min={1} max={100} disabled={disabled} onChange={(v) => patch({ max_adds_per_hour: v })} />
            <NumField id="boost-max-round" label="单轮最大添种 (1-100)" value={draft.max_adds_per_round} min={1} max={100} disabled={disabled} onChange={(v) => patch({ max_adds_per_round: v })} />
            <NumField id="boost-global-up" label="全局上传停止阈值 (KiB/s)" value={draft.global_max_upspeed_kib} disabled={disabled} onChange={(v) => patch({ global_max_upspeed_kib: v })} />
            <NumField id="boost-global-dl" label="全局下载停止阈值 (KiB/s)" value={draft.global_max_dlspeed_kib} disabled={disabled} onChange={(v) => patch({ global_max_dlspeed_kib: v })} />
          </div>

          <div className="cm-boost-row">
            <BoolChip
              label="启用低水位动态淘汰"
              checked={draft.dynamic_delete}
              disabled={disabled}
              onChange={(v) => patch({ dynamic_delete: v })}
            />
            <BoolChip
              label="对全部下载执行配额门禁"
              checked={draft.enforce_budget_on_all}
              disabled={disabled}
              onChange={(v) => patch({ enforce_budget_on_all: v })}
            />
          </div>
        </div>
      </Card>

      <Card title="免费到期中断与条件删种" description="配置保种保护天数、Free 过期清理及达标/超时淘汰规则。">
        <div className="cm-boost-shell">
          <div className="cm-boost-grid">
            <NumField id="boost-hold" label="H&R / 汰换保留天数 (0-365)" value={draft.hold_days} min={0} max={365} disabled={disabled} onChange={(v) => patch({ hold_days: v })} />
            <NumField id="boost-max-seed-hours" label="最长做种小时数" value={draft.max_seed_hours} disabled={disabled} onChange={(v) => patch({ max_seed_hours: v })} />
            <NumField id="boost-target-task-ratio" label="单种达标分享率" value={draft.target_task_ratio} disabled={disabled} onChange={(v) => patch({ target_task_ratio: v })} />
            <NumField id="boost-target-uploaded" label="单种达标上传量 (GiB)" value={draft.target_uploaded_gib} disabled={disabled} onChange={(v) => patch({ target_uploaded_gib: v })} />
            <NumField id="boost-max-dl-hours" label="最长下载超时 (小时)" value={draft.max_download_hours} disabled={disabled} onChange={(v) => patch({ max_download_hours: v })} />
            <NumField id="boost-min-avg-up" label="最低平均上传速率 (KiB/s)" value={draft.min_avg_upspeed_kib} disabled={disabled} onChange={(v) => patch({ min_avg_upspeed_kib: v })} />
            <NumField id="boost-max-inactive" label="最长无活动时间 (分钟)" value={draft.max_inactive_minutes} disabled={disabled} onChange={(v) => patch({ max_inactive_minutes: v })} />
          </div>

          <div className="cm-boost-row">
            <BoolChip
              label="免费到期自动中断 / 删种"
              checked={draft.delete_on_free_expired}
              disabled={disabled}
              onChange={(v) => patch({ delete_on_free_expired: v })}
            />
            <BoolChip
              label="自动清理过期 / 淘汰文件"
              checked={draft.auto_cleanup_files}
              disabled={disabled}
              onChange={(v) => patch({ auto_cleanup_files: v })}
            />
          </div>
        </div>
      </Card>

      <Card title="投递目录、标签与下载限速" description="设置推送到下载器的相对目录、分类标签、单种限速及分块策略。">
        <div className="cm-boost-shell">
          <div className="cm-boost-grid">
            <StrField id="boost-rel-dir" label="投递相对目录" value={draft.relative_directory} disabled={disabled} onChange={(v) => patch({ relative_directory: v })} />
            <StrField id="boost-category" label="下载器分类" value={draft.category} placeholder="boost" disabled={disabled} onChange={(v) => patch({ category: v })} />
            <StrField id="boost-tags" label="下载器标签（逗号分隔）" value={draft.tags_text} placeholder="brush, free" disabled={disabled} onChange={(v) => patch({ tags_text: v })} />
            <NumField id="boost-up-limit" label="单种上传限速 (KiB/s)" value={draft.upload_limit_kib} disabled={disabled} onChange={(v) => patch({ upload_limit_kib: v })} />
            <NumField id="boost-dl-limit" label="单种下载限速 (KiB/s)" value={draft.download_limit_kib} disabled={disabled} onChange={(v) => patch({ download_limit_kib: v })} />
          </div>

          <div className="cm-boost-row">
            <BoolChip
              label="顺序下载"
              checked={draft.sequential}
              disabled={disabled}
              onChange={(v) => patch({ sequential: v })}
            />
            <BoolChip
              label="先下载首尾分块"
              checked={draft.first_last_piece}
              disabled={disabled}
              onChange={(v) => patch({ first_last_piece: v })}
            />
          </div>
        </div>
      </Card>

      <RulesEditor
        rules={draft.rules}
        sites={sites}
        disabled={disabled}
        onChange={(rules) => patch({ rules })}
      />

      {error && (
        <Card title="配置校验提示">
          <p role="alert">{error}</p>
        </Card>
      )}

      <ActionBar
        align="end"
        items={[
          {
            id: "save",
            label: "保存刷流配置",
            tone: "primary",
            disabled: !editable,
            loading: saving,
            onClick: () => void handleSave(),
          },
        ]}
      />
    </div>
  );
}
