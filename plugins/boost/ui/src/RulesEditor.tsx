import { useState } from "react";
import type { OptionView } from "@crawler-media/plugin-ui-sdk";
import { Card, FormField } from "@crawler-media/plugin-ui-kit";

import { emptyRuleDraft, type BoostRuleDraft, type TriBool } from "./configModel";
import {
  ALL_CATEGORY_OPTIONS,
  CORE_CATEGORY_OPTIONS,
  FREE_MODE_OPTIONS,
  type FreeMode,
} from "./shared";

function TriSelect({
  id,
  value,
  disabled,
  onChange,
}: {
  id: string;
  value: TriBool;
  disabled: boolean;
  onChange: (v: TriBool) => void;
}) {
  return (
    <select
      id={id}
      disabled={disabled}
      value={value}
      onChange={(e) => onChange(e.target.value as TriBool)}
      className="cm-boost-select"
    >
      <option value="inherit">继承全局</option>
      <option value="true">开启</option>
      <option value="false">关闭</option>
    </select>
  );
}

function RuleNumInput({
  id,
  label,
  value,
  min = 0,
  max,
  disabled,
  onChange,
}: {
  id: string;
  label: string;
  value: number | "";
  min?: number;
  max?: number;
  disabled: boolean;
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
        placeholder="继承全局"
        disabled={disabled}
        value={value}
        onChange={(e) => {
          const raw = e.target.value.trim();
          if (raw === "") onChange("");
          else {
            const parsed = Number(raw);
            if (Number.isFinite(parsed)) onChange(parsed);
          }
        }}
        className="cm-boost-input"
      />
    </FormField>
  );
}

function countAdvancedOverrides(rule: BoostRuleDraft): number {
  let count = 0;
  if (rule.min_leechers !== "") count += 1;
  if (rule.max_pub_age_minutes !== "") count += 1;
  if (rule.include_regex.trim() !== "") count += 1;
  if (rule.exclude_regex.trim() !== "") count += 1;
  if (rule.target_uploaded_gib !== "") count += 1;
  if (rule.max_download_hours !== "") count += 1;
  if (rule.min_avg_upspeed_kib !== "") count += 1;
  if (rule.max_inactive_minutes !== "") count += 1;
  if (rule.sequential !== "inherit") count += 1;
  if (rule.first_last_piece !== "inherit") count += 1;
  return count;
}

function RuleItemCard({
  rule,
  index,
  siteName,
  disabled,
  onPatch,
  onRemove,
}: {
  rule: BoostRuleDraft;
  index: number;
  siteName: string;
  disabled: boolean;
  onPatch: (partial: Partial<BoostRuleDraft>) => void;
  onRemove: () => void;
}) {
  const catOptions = ALL_CATEGORY_OPTIONS.filter(
    (c) => CORE_CATEGORY_OPTIONS.some((core) => core.id === c.id) || rule.categories.includes(c.id),
  );
  const advancedCount = countAdvancedOverrides(rule);

  return (
    <Card
      title={`规则 #${index + 1}: ${siteName}`}
      actions={
        <div className="cm-boost-row">
          <label className="cm-boost-chip">
            <input
              type="checkbox"
              disabled={disabled}
              checked={rule.enabled}
              onChange={(e) => onPatch({ enabled: e.target.checked })}
            />
            <span>启用</span>
          </label>
          <button
            type="button"
            className="cm-plugin-btn"
            data-tone="danger"
            disabled={disabled}
            onClick={onRemove}
          >
            删除规则
          </button>
        </div>
      }
    >
      <div className="cm-boost-shell">
        <FormField label="覆盖分类（不选则继承全局）">
          <div className="cm-boost-row">
            {catOptions.map((cat) => (
              <label key={cat.id} className="cm-boost-chip">
                <input
                  type="checkbox"
                  disabled={disabled}
                  checked={rule.categories.includes(cat.id)}
                  onChange={() =>
                    onPatch({
                      categories: rule.categories.includes(cat.id)
                        ? rule.categories.filter((c) => c !== cat.id)
                        : [...rule.categories, cat.id],
                    })
                  }
                />
                <span>{cat.label}</span>
              </label>
            ))}
          </div>
        </FormField>

        <div className="cm-boost-grid">
          <FormField label="促销模式" htmlFor={`rule-free-${index}`}>
            <select
              id={`rule-free-${index}`}
              disabled={disabled}
              value={rule.free_mode}
              onChange={(e) => onPatch({ free_mode: e.target.value as FreeMode | "" })}
              className="cm-boost-select"
            >
              <option value="">继承全局</option>
              {FREE_MODE_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </select>
          </FormField>

          <FormField label="排除 H&R" htmlFor={`rule-hr-${index}`}>
            <TriSelect
              id={`rule-hr-${index}`}
              value={rule.exclude_hr}
              disabled={disabled}
              onChange={(v) => onPatch({ exclude_hr: v })}
            />
          </FormField>

          <FormField label="免费到期删种" htmlFor={`rule-free-exp-${index}`}>
            <TriSelect
              id={`rule-free-exp-${index}`}
              value={rule.delete_on_free_expired}
              disabled={disabled}
              onChange={(v) => onPatch({ delete_on_free_expired: v })}
            />
          </FormField>

          <RuleNumInput
            id={`rule-adds-${index}`}
            label="单轮最大添种 (1-100)"
            value={rule.max_adds_per_round}
            min={1}
            max={100}
            disabled={disabled}
            onChange={(v) => onPatch({ max_adds_per_round: v })}
          />

          <RuleNumInput
            id={`rule-hold-${index}`}
            label="保种天数 (0-365)"
            value={rule.hold_days}
            min={0}
            max={365}
            disabled={disabled}
            onChange={(v) => onPatch({ hold_days: v })}
          />

          <RuleNumInput
            id={`rule-min-seeders-${index}`}
            label="最低做种数"
            value={rule.min_seeders}
            disabled={disabled}
            onChange={(v) => onPatch({ min_seeders: v })}
          />

          <RuleNumInput
            id={`rule-max-seeders-${index}`}
            label="最高做种数"
            value={rule.max_seeders}
            disabled={disabled}
            onChange={(v) => onPatch({ max_seeders: v })}
          />

          <RuleNumInput
            id={`rule-min-size-${index}`}
            label="最小体积 (GiB)"
            value={rule.min_size_gib}
            disabled={disabled}
            onChange={(v) => onPatch({ min_size_gib: v })}
          />

          <RuleNumInput
            id={`rule-max-size-${index}`}
            label="最大体积 (GiB)"
            value={rule.max_size_gib}
            disabled={disabled}
            onChange={(v) => onPatch({ max_size_gib: v })}
          />

          <RuleNumInput
            id={`rule-site-ratio-${index}`}
            label="站点目标分享率"
            value={rule.target_site_ratio}
            disabled={disabled}
            onChange={(v) => onPatch({ target_site_ratio: v })}
          />

          <RuleNumInput
            id={`rule-task-ratio-${index}`}
            label="单种达标分享率"
            value={rule.target_task_ratio}
            disabled={disabled}
            onChange={(v) => onPatch({ target_task_ratio: v })}
          />

          <RuleNumInput
            id={`rule-seed-hours-${index}`}
            label="最长做种小时数"
            value={rule.max_seed_hours}
            disabled={disabled}
            onChange={(v) => onPatch({ max_seed_hours: v })}
          />

          <FormField label="生效时段 (HH:MM-HH:MM)" htmlFor={`rule-hours-${index}`}>
            <input
              id={`rule-hours-${index}`}
              type="text"
              placeholder="00:00-23:59"
              disabled={disabled}
              value={rule.active_hours}
              onChange={(e) => onPatch({ active_hours: e.target.value })}
              className="cm-boost-input"
            />
          </FormField>

          <FormField label="投递相对目录" htmlFor={`rule-dir-${index}`}>
            <input
              id={`rule-dir-${index}`}
              type="text"
              placeholder="继承全局"
              disabled={disabled}
              value={rule.relative_directory}
              onChange={(e) => onPatch({ relative_directory: e.target.value })}
              className="cm-boost-input"
            />
          </FormField>

          <FormField label="下载器分类" htmlFor={`rule-cat-${index}`}>
            <input
              id={`rule-cat-${index}`}
              type="text"
              placeholder="继承全局"
              disabled={disabled}
              value={rule.category}
              onChange={(e) => onPatch({ category: e.target.value })}
              className="cm-boost-input"
            />
          </FormField>

          <FormField label="附加标签（逗号分隔）" htmlFor={`rule-tags-${index}`}>
            <input
              id={`rule-tags-${index}`}
              type="text"
              placeholder="tag1, tag2"
              disabled={disabled}
              value={rule.tags_text}
              onChange={(e) => onPatch({ tags_text: e.target.value })}
              className="cm-boost-input"
            />
          </FormField>

          <RuleNumInput
            id={`rule-up-limit-${index}`}
            label="上传限速 (KiB/s)"
            value={rule.upload_limit_kib}
            disabled={disabled}
            onChange={(v) => onPatch({ upload_limit_kib: v })}
          />

          <RuleNumInput
            id={`rule-dl-limit-${index}`}
            label="下载限速 (KiB/s)"
            value={rule.download_limit_kib}
            disabled={disabled}
            onChange={(v) => onPatch({ download_limit_kib: v })}
          />
        </div>

        <details className="cm-boost-details" open={advancedCount > 0}>
          <summary className="cm-boost-details-summary">
            高级覆盖条件{advancedCount > 0 ? `（已配置 ${advancedCount} 项）` : "（点击展开）"}
          </summary>
          <div className="cm-boost-grid" style={{ marginTop: 12 }}>
            <RuleNumInput
              id={`rule-min-leechers-${index}`}
              label="最低下载人数"
              value={rule.min_leechers}
              disabled={disabled}
              onChange={(v) => onPatch({ min_leechers: v })}
            />

            <RuleNumInput
              id={`rule-pub-age-${index}`}
              label="最大发布时间 (分钟)"
              value={rule.max_pub_age_minutes}
              disabled={disabled}
              onChange={(v) => onPatch({ max_pub_age_minutes: v })}
            />

            <FormField label="标题包含正则" htmlFor={`rule-inc-regex-${index}`}>
              <input
                id={`rule-inc-regex-${index}`}
                type="text"
                placeholder="继承全局"
                disabled={disabled}
                value={rule.include_regex}
                onChange={(e) => onPatch({ include_regex: e.target.value })}
                className="cm-boost-input"
              />
            </FormField>

            <FormField label="标题排除正则" htmlFor={`rule-exc-regex-${index}`}>
              <input
                id={`rule-exc-regex-${index}`}
                type="text"
                placeholder="继承全局"
                disabled={disabled}
                value={rule.exclude_regex}
                onChange={(e) => onPatch({ exclude_regex: e.target.value })}
                className="cm-boost-input"
              />
            </FormField>

            <RuleNumInput
              id={`rule-target-uploaded-${index}`}
              label="单种达标上传量 (GiB)"
              value={rule.target_uploaded_gib}
              disabled={disabled}
              onChange={(v) => onPatch({ target_uploaded_gib: v })}
            />

            <RuleNumInput
              id={`rule-max-dl-hours-${index}`}
              label="最长下载超时 (小时)"
              value={rule.max_download_hours}
              disabled={disabled}
              onChange={(v) => onPatch({ max_download_hours: v })}
            />

            <RuleNumInput
              id={`rule-min-avg-up-${index}`}
              label="最低平均上传速率 (KiB/s)"
              value={rule.min_avg_upspeed_kib}
              disabled={disabled}
              onChange={(v) => onPatch({ min_avg_upspeed_kib: v })}
            />

            <RuleNumInput
              id={`rule-max-inactive-${index}`}
              label="最长无活动时间 (分钟)"
              value={rule.max_inactive_minutes}
              disabled={disabled}
              onChange={(v) => onPatch({ max_inactive_minutes: v })}
            />

            <FormField label="顺序下载" htmlFor={`rule-sequential-${index}`}>
              <TriSelect
                id={`rule-sequential-${index}`}
                value={rule.sequential}
                disabled={disabled}
                onChange={(v) => onPatch({ sequential: v })}
              />
            </FormField>

            <FormField label="先下载首尾分块" htmlFor={`rule-first-last-${index}`}>
              <TriSelect
                id={`rule-first-last-${index}`}
                value={rule.first_last_piece}
                disabled={disabled}
                onChange={(v) => onPatch({ first_last_piece: v })}
              />
            </FormField>
          </div>
        </details>
      </div>
    </Card>
  );
}

export function RulesEditor({
  rules,
  sites,
  disabled,
  onChange,
}: {
  rules: BoostRuleDraft[];
  sites: OptionView[];
  disabled: boolean;
  onChange: (nextRules: BoostRuleDraft[]) => void;
}) {
  const [candidateSiteId, setCandidateSiteId] = useState("");
  const configuredIds = new Set(rules.map((r) => r.site_id));
  const availableSites = sites.filter((s) => !configuredIds.has(s.id));
  const selectedSiteId =
    candidateSiteId && availableSites.some((s) => s.id === candidateSiteId)
      ? candidateSiteId
      : (availableSites[0]?.id ?? "");

  return (
    <Card
      title={`多站点独立规则 (${rules.length}/16)`}
      description="按站点覆盖全局分类、Free 模式、大小/做种过滤、免费到期删种与投递限速参数。"
    >
      <div className="cm-boost-shell">
        <div className="cm-boost-row">
          <select
            aria-label="选择要新增规则的站点"
            disabled={disabled || availableSites.length === 0 || rules.length >= 16}
            value={selectedSiteId}
            onChange={(e) => setCandidateSiteId(e.target.value)}
            className="cm-boost-select"
            style={{ width: "auto", minWidth: 200 }}
          >
            {availableSites.length === 0 ? (
              <option value="">暂无更多可添加站点</option>
            ) : (
              availableSites.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>
              ))
            )}
          </select>
          <button
            type="button"
            className="cm-plugin-btn"
            disabled={disabled || !selectedSiteId || rules.length >= 16}
            onClick={() => {
              if (!selectedSiteId) return;
              onChange([...rules, emptyRuleDraft(selectedSiteId)]);
            }}
          >
            + 添加站点规则
          </button>
        </div>

        {rules.map((rule, idx) => {
          const siteName =
            sites.find((s) => s.id === rule.site_id)?.name ?? `${rule.site_id} (已失效)`;
          return (
            <RuleItemCard
              key={rule.site_id}
              rule={rule}
              index={idx}
              siteName={siteName}
              disabled={disabled}
              onPatch={(partial) =>
                onChange(rules.map((item, i) => (i === idx ? { ...item, ...partial } : item)))
              }
              onRemove={() => onChange(rules.filter((_, i) => i !== idx))}
            />
          );
        })}
      </div>
    </Card>
  );
}
