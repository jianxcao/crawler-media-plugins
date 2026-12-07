import type { FreeMode } from "./shared";

export const GIB = 1024 ** 3;
export const KIB = 1024;
export const ACTIVE_HOURS_RE = /^([01]\d|2[0-3]):[0-5]\d-([01]\d|2[0-3]):[0-5]\d$/;

export type TriBool = "inherit" | "true" | "false";

export interface BoostRuleDraft {
  site_id: string;
  enabled: boolean;
  categories: string[];
  free_mode: FreeMode | "";
  exclude_hr: TriBool;
  min_seeders: number | "";
  max_seeders: number | "";
  min_leechers: number | "";
  min_size_gib: number | "";
  max_size_gib: number | "";
  max_pub_age_minutes: number | "";
  include_regex: string;
  exclude_regex: string;
  active_hours: string;
  target_site_ratio: number | "";
  hold_days: number | "";
  max_adds_per_round: number | "";
  delete_on_free_expired: TriBool;
  max_seed_hours: number | "";
  target_task_ratio: number | "";
  target_uploaded_gib: number | "";
  max_download_hours: number | "";
  min_avg_upspeed_kib: number | "";
  max_inactive_minutes: number | "";
  relative_directory: string;
  category: string;
  tags_text: string;
  upload_limit_kib: number | "";
  download_limit_kib: number | "";
  sequential: TriBool;
  first_last_piece: TriBool;
}

export interface BoostDraft {
  sites: string[];
  downloader_id: string;
  dry_run: boolean;
  budget_gib: number | "";
  min_free_disk_gib: number | "";
  watermark_low_gib: number | "";
  dynamic_delete: boolean;
  enforce_budget_on_all: boolean;
  max_active: number | "";
  max_downloading: number | "";
  max_adds_per_hour: number | "";
  max_adds_per_round: number | "";
  global_max_upspeed_kib: number | "";
  global_max_dlspeed_kib: number | "";
  categories: string[];
  free_mode: FreeMode;
  exclude_hr: boolean;
  min_seeders: number | "";
  max_seeders: number | "";
  min_leechers: number | "";
  min_size_gib: number | "";
  max_size_gib: number | "";
  max_pub_age_minutes: number | "";
  include_regex: string;
  exclude_regex: string;
  active_hours: string;
  target_site_ratio: number | "";
  hold_days: number | "";
  auto_cleanup_files: boolean;
  delete_on_free_expired: boolean;
  max_seed_hours: number | "";
  target_task_ratio: number | "";
  target_uploaded_gib: number | "";
  max_download_hours: number | "";
  min_avg_upspeed_kib: number | "";
  max_inactive_minutes: number | "";
  relative_directory: string;
  category: string;
  tags_text: string;
  upload_limit_kib: number | "";
  download_limit_kib: number | "";
  sequential: boolean;
  first_last_piece: boolean;
  rules: BoostRuleDraft[];
}

function fromUnit(raw: unknown, divisor: number): number | "" {
  if (raw === undefined || raw === null || raw === "") return "";
  const num = Number(raw);
  if (!Number.isFinite(num) || num < 0) return "";
  return Number((num / divisor).toFixed(4));
}

function optNum(raw: unknown): number | "" {
  if (raw === undefined || raw === null || raw === "") return "";
  const num = Number(raw);
  return Number.isFinite(num) ? num : "";
}

function numOr(value: number | "", fallback: number): number {
  return value === "" || !Number.isFinite(value) ? fallback : value;
}

function triBoolFrom(raw: unknown): TriBool {
  if (raw === true) return "true";
  if (raw === false) return "false";
  return "inherit";
}

function parseFreeMode(v: Record<string, unknown>, fallback: FreeMode): FreeMode {
  if (v.free_mode === "2x_free" || v.free_mode === "free" || v.free_mode === "any") {
    return v.free_mode;
  }
  if (v.free_only === false) return "any";
  return fallback;
}

function parseTags(raw: unknown): string[] {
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

export function splitTagsText(text: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of text.split(",")) {
    const trimmed = part.trim();
    if (trimmed && !seen.has(trimmed)) {
      seen.add(trimmed);
      out.push(trimmed);
    }
  }
  return out;
}

export function emptyRuleDraft(siteId = ""): BoostRuleDraft {
  return {
    site_id: siteId,
    enabled: true,
    categories: [],
    free_mode: "",
    exclude_hr: "inherit",
    min_seeders: "",
    max_seeders: "",
    min_leechers: "",
    min_size_gib: "",
    max_size_gib: "",
    max_pub_age_minutes: "",
    include_regex: "",
    exclude_regex: "",
    active_hours: "",
    target_site_ratio: "",
    hold_days: "",
    max_adds_per_round: "",
    delete_on_free_expired: "inherit",
    max_seed_hours: "",
    target_task_ratio: "",
    target_uploaded_gib: "",
    max_download_hours: "",
    min_avg_upspeed_kib: "",
    max_inactive_minutes: "",
    relative_directory: "",
    category: "",
    tags_text: "",
    upload_limit_kib: "",
    download_limit_kib: "",
    sequential: "inherit",
    first_last_piece: "inherit",
  };
}

function ruleToDraft(raw: unknown): BoostRuleDraft | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const r = raw as Record<string, unknown>;
  const siteId = String(r.site_id ?? "").trim();
  if (!siteId) return null;
  const freeMode: FreeMode | "" =
    r.free_mode === "2x_free" || r.free_mode === "free" || r.free_mode === "any"
      ? r.free_mode
      : r.free_only === false
        ? "any"
        : r.free_only === true
          ? "free"
          : "";
  return {
    site_id: siteId,
    enabled: r.enabled !== false,
    categories: parseTags(r.categories),
    free_mode: freeMode,
    exclude_hr: triBoolFrom(r.exclude_hr),
    min_seeders: optNum(r.min_seeders),
    max_seeders: optNum(r.max_seeders),
    min_leechers: optNum(r.min_leechers),
    min_size_gib: fromUnit(r.min_size_bytes, GIB),
    max_size_gib: fromUnit(r.max_size_bytes, GIB),
    max_pub_age_minutes: optNum(r.max_pub_age_minutes),
    include_regex: String(r.include_regex ?? ""),
    exclude_regex: String(r.exclude_regex ?? ""),
    active_hours: String(r.active_hours ?? ""),
    target_site_ratio: optNum(r.target_site_ratio),
    hold_days: optNum(r.hold_days),
    max_adds_per_round: optNum(r.max_adds_per_round),
    delete_on_free_expired: triBoolFrom(r.delete_on_free_expired),
    max_seed_hours: optNum(r.max_seed_hours),
    target_task_ratio: optNum(r.target_task_ratio),
    target_uploaded_gib: fromUnit(r.target_uploaded_bytes, GIB),
    max_download_hours: optNum(r.max_download_hours),
    min_avg_upspeed_kib: fromUnit(r.min_avg_upspeed_bytes, KIB),
    max_inactive_minutes: optNum(r.max_inactive_minutes),
    relative_directory: String(r.relative_directory ?? ""),
    category: String(r.category ?? ""),
    tags_text: parseTags(r.tags).join(", "),
    upload_limit_kib: fromUnit(r.upload_limit_bytes, KIB),
    download_limit_kib: fromUnit(r.download_limit_bytes, KIB),
    sequential: triBoolFrom(r.sequential),
    first_last_piece: triBoolFrom(r.first_last_piece),
  };
}

export function toDraft(values?: Readonly<Record<string, unknown>>): BoostDraft {
  const v = (values ?? {}) as Record<string, unknown>;
  const rulesRaw = Array.isArray(v.rules) ? v.rules : [];
  const rules = rulesRaw.map(ruleToDraft).filter((item): item is BoostRuleDraft => item !== null);
  return {
    sites: parseTags(v.sites),
    downloader_id: String(v.downloader_id ?? ""),
    dry_run: v.dry_run !== undefined ? v.dry_run === true : true,
    budget_gib: fromUnit(v.budget_bytes, GIB),
    min_free_disk_gib: v.min_free_disk_bytes !== undefined ? fromUnit(v.min_free_disk_bytes, GIB) : 0,
    watermark_low_gib: fromUnit(v.watermark_low_bytes, GIB),
    dynamic_delete: v.dynamic_delete === true,
    enforce_budget_on_all: v.enforce_budget_on_all === true,
    max_active: Number(v.max_active ?? 20),
    max_downloading: optNum(v.max_downloading),
    max_adds_per_hour: Number(v.max_adds_per_hour ?? 10),
    max_adds_per_round: Number(v.max_adds_per_round ?? 20),
    global_max_upspeed_kib: fromUnit(v.global_max_upspeed_bytes, KIB),
    global_max_dlspeed_kib: fromUnit(v.global_max_dlspeed_bytes, KIB),
    categories: parseTags(v.categories),
    free_mode: parseFreeMode(v, "free"),
    exclude_hr: v.exclude_hr !== undefined ? v.exclude_hr === true : true,
    min_seeders: Number(v.min_seeders ?? 1),
    max_seeders: optNum(v.max_seeders),
    min_leechers: optNum(v.min_leechers),
    min_size_gib: fromUnit(v.min_size_bytes, GIB),
    max_size_gib: fromUnit(v.max_size_bytes, GIB),
    max_pub_age_minutes: optNum(v.max_pub_age_minutes),
    include_regex: String(v.include_regex ?? ""),
    exclude_regex: String(v.exclude_regex ?? ""),
    active_hours: String(v.active_hours ?? ""),
    target_site_ratio: optNum(v.target_site_ratio),
    hold_days: Number(v.hold_days ?? 0),
    auto_cleanup_files: v.auto_cleanup_files === true,
    delete_on_free_expired: v.delete_on_free_expired === true,
    max_seed_hours: optNum(v.max_seed_hours),
    target_task_ratio: optNum(v.target_task_ratio),
    target_uploaded_gib: fromUnit(v.target_uploaded_bytes, GIB),
    max_download_hours: optNum(v.max_download_hours),
    min_avg_upspeed_kib: fromUnit(v.min_avg_upspeed_bytes, KIB),
    max_inactive_minutes: optNum(v.max_inactive_minutes),
    relative_directory: String(v.relative_directory ?? ""),
    category: String(v.category ?? ""),
    tags_text: parseTags(v.tags).join(", "),
    upload_limit_kib: fromUnit(v.upload_limit_bytes, KIB),
    download_limit_kib: fromUnit(v.download_limit_bytes, KIB),
    sequential: v.sequential === true,
    first_last_piece: v.first_last_piece === true,
    rules,
  };
}

function setOptInt(target: Record<string, unknown>, key: string, val: number | "", scale = 1, min = 0, max?: number) {
  if (val === "" || !Number.isFinite(val)) return;
  let scaled = Math.round(val * scale);
  if (scaled < min) scaled = min;
  if (max !== undefined && scaled > max) scaled = max;
  target[key] = scaled;
}

function setOptFloat(target: Record<string, unknown>, key: string, val: number | "", min = 0) {
  if (val === "" || !Number.isFinite(val)) return;
  target[key] = Math.max(min, val);
}

function setOptStr(target: Record<string, unknown>, key: string, val: string) {
  const trimmed = val.trim();
  if (trimmed) target[key] = trimmed;
}

function setTriBool(target: Record<string, unknown>, key: string, val: TriBool) {
  if (val === "true") target[key] = true;
  else if (val === "false") target[key] = false;
}

function ruleToPayload(rule: BoostRuleDraft): Record<string, unknown> {
  const out: Record<string, unknown> = {
    site_id: rule.site_id.trim(),
    enabled: rule.enabled,
  };
  if (rule.categories.length > 0) out.categories = rule.categories;
  if (rule.free_mode !== "") {
    out.free_mode = rule.free_mode;
    out.free_only = rule.free_mode !== "any";
  }
  setTriBool(out, "exclude_hr", rule.exclude_hr);
  setOptInt(out, "min_seeders", rule.min_seeders, 1, 0);
  setOptInt(out, "max_seeders", rule.max_seeders, 1, 0);
  setOptInt(out, "min_leechers", rule.min_leechers, 1, 0);
  setOptInt(out, "min_size_bytes", rule.min_size_gib, GIB, 0);
  setOptInt(out, "max_size_bytes", rule.max_size_gib, GIB, 0);
  setOptInt(out, "max_pub_age_minutes", rule.max_pub_age_minutes, 1, 0);
  setOptStr(out, "include_regex", rule.include_regex);
  setOptStr(out, "exclude_regex", rule.exclude_regex);
  setOptStr(out, "active_hours", rule.active_hours);
  setOptFloat(out, "target_site_ratio", rule.target_site_ratio, 0);
  setOptInt(out, "hold_days", rule.hold_days, 1, 0, 365);
  setOptInt(out, "max_adds_per_round", rule.max_adds_per_round, 1, 1, 100);
  setTriBool(out, "delete_on_free_expired", rule.delete_on_free_expired);
  setOptFloat(out, "max_seed_hours", rule.max_seed_hours, 0);
  setOptFloat(out, "target_task_ratio", rule.target_task_ratio, 0);
  setOptInt(out, "target_uploaded_bytes", rule.target_uploaded_gib, GIB, 0);
  setOptFloat(out, "max_download_hours", rule.max_download_hours, 0);
  setOptInt(out, "min_avg_upspeed_bytes", rule.min_avg_upspeed_kib, KIB, 0);
  setOptInt(out, "max_inactive_minutes", rule.max_inactive_minutes, 1, 0);
  setOptStr(out, "relative_directory", rule.relative_directory);
  setOptStr(out, "category", rule.category);
  const tags = splitTagsText(rule.tags_text);
  if (tags.length > 0) out.tags = tags;
  setOptInt(out, "upload_limit_bytes", rule.upload_limit_kib, KIB, 0);
  setOptInt(out, "download_limit_bytes", rule.download_limit_kib, KIB, 0);
  setTriBool(out, "sequential", rule.sequential);
  setTriBool(out, "first_last_piece", rule.first_last_piece);
  return out;
}

export function toPayload(draft: BoostDraft): Record<string, unknown> {
  const payload: Record<string, unknown> = {
    sites: draft.sites,
    downloader_id: draft.downloader_id.trim(),
    dry_run: draft.dry_run,
    min_free_disk_bytes: Math.max(0, Math.round(numOr(draft.min_free_disk_gib, 0) * GIB)),
    dynamic_delete: draft.dynamic_delete,
    enforce_budget_on_all: draft.enforce_budget_on_all,
    max_active: Math.max(1, Math.min(200, Math.trunc(numOr(draft.max_active, 20)))),
    max_adds_per_hour: Math.max(1, Math.min(100, Math.trunc(numOr(draft.max_adds_per_hour, 10)))),
    max_adds_per_round: Math.max(1, Math.min(100, Math.trunc(numOr(draft.max_adds_per_round, 20)))),
    categories: draft.categories,
    free_mode: draft.free_mode,
    free_only: draft.free_mode !== "any",
    exclude_hr: draft.exclude_hr,
    min_seeders: Math.max(0, Math.trunc(numOr(draft.min_seeders, 1))),
    hold_days: Math.max(0, Math.min(365, Math.trunc(numOr(draft.hold_days, 0)))),
    auto_cleanup_files: draft.auto_cleanup_files,
    delete_on_free_expired: draft.delete_on_free_expired,
    tags: splitTagsText(draft.tags_text),
    sequential: draft.sequential,
    first_last_piece: draft.first_last_piece,
    rules: draft.rules.filter((r) => r.site_id.trim().length > 0).map(ruleToPayload),
  };

  setOptInt(payload, "budget_bytes", draft.budget_gib, GIB, 0);
  setOptInt(payload, "watermark_low_bytes", draft.watermark_low_gib, GIB, 0);
  setOptInt(payload, "max_downloading", draft.max_downloading, 1, 1, 200);
  setOptInt(payload, "global_max_upspeed_bytes", draft.global_max_upspeed_kib, KIB, 0);
  setOptInt(payload, "global_max_dlspeed_bytes", draft.global_max_dlspeed_kib, KIB, 0);
  setOptInt(payload, "max_seeders", draft.max_seeders, 1, 0);
  setOptInt(payload, "min_leechers", draft.min_leechers, 1, 0);
  setOptInt(payload, "min_size_bytes", draft.min_size_gib, GIB, 0);
  setOptInt(payload, "max_size_bytes", draft.max_size_gib, GIB, 0);
  setOptInt(payload, "max_pub_age_minutes", draft.max_pub_age_minutes, 1, 0);
  setOptStr(payload, "include_regex", draft.include_regex);
  setOptStr(payload, "exclude_regex", draft.exclude_regex);
  setOptStr(payload, "active_hours", draft.active_hours);
  setOptFloat(payload, "target_site_ratio", draft.target_site_ratio, 0);
  setOptFloat(payload, "max_seed_hours", draft.max_seed_hours, 0);
  setOptFloat(payload, "target_task_ratio", draft.target_task_ratio, 0);
  setOptInt(payload, "target_uploaded_bytes", draft.target_uploaded_gib, GIB, 0);
  setOptFloat(payload, "max_download_hours", draft.max_download_hours, 0);
  setOptInt(payload, "min_avg_upspeed_bytes", draft.min_avg_upspeed_kib, KIB, 0);
  setOptInt(payload, "max_inactive_minutes", draft.max_inactive_minutes, 1, 0);
  setOptStr(payload, "relative_directory", draft.relative_directory);
  setOptStr(payload, "category", draft.category);
  setOptInt(payload, "upload_limit_bytes", draft.upload_limit_kib, KIB, 0);
  setOptInt(payload, "download_limit_bytes", draft.download_limit_kib, KIB, 0);
  return payload;
}

export function validateDraft(draft: BoostDraft): string | null {
  const ah = draft.active_hours.trim();
  if (ah && !ACTIVE_HOURS_RE.test(ah)) {
    return "全局生效时段格式需为 HH:MM-HH:MM（例如 00:00-08:00）。";
  }
  if (
    draft.budget_gib !== "" &&
    draft.watermark_low_gib !== "" &&
    draft.watermark_low_gib > draft.budget_gib
  ) {
    return "低水位目标不能高于总空间预算。";
  }

  const globalMinSeeders = Math.max(0, Math.trunc(numOr(draft.min_seeders, 1)));
  const globalMaxSeeders =
    draft.max_seeders === "" || !Number.isFinite(draft.max_seeders)
      ? null
      : Math.max(0, Math.round(draft.max_seeders));
  if (globalMaxSeeders !== null && globalMaxSeeders < globalMinSeeders) {
    return "全局最高做种数不能小于最低做种数。";
  }

  const globalMinSizeBytes =
    draft.min_size_gib === "" || !Number.isFinite(draft.min_size_gib)
      ? null
      : Math.max(0, Math.round(draft.min_size_gib * GIB));
  const globalMaxSizeBytes =
    draft.max_size_gib === "" || !Number.isFinite(draft.max_size_gib)
      ? null
      : Math.max(0, Math.round(draft.max_size_gib * GIB));
  if (
    globalMinSizeBytes !== null &&
    globalMaxSizeBytes !== null &&
    globalMaxSizeBytes < globalMinSizeBytes
  ) {
    return "全局最大体积不能小于最小体积。";
  }

  if (draft.rules.length > 16) {
    return "多站点独立规则最多配置 16 条。";
  }
  const seenSites = new Set<string>();
  for (const rule of draft.rules) {
    const sid = rule.site_id.trim();
    if (!sid) return "存在未选择站点的覆盖规则。";
    if (seenSites.has(sid)) return `站点 ${sid} 存在重复规则。`;
    seenSites.add(sid);
    const rah = rule.active_hours.trim();
    if (rah && !ACTIVE_HOURS_RE.test(rah)) {
      return `站点 ${sid} 的生效时段格式需为 HH:MM-HH:MM。`;
    }

    const effectiveMinSeeders =
      rule.min_seeders === "" || !Number.isFinite(rule.min_seeders)
        ? globalMinSeeders
        : Math.max(0, Math.round(rule.min_seeders));
    const effectiveMaxSeeders =
      rule.max_seeders === "" || !Number.isFinite(rule.max_seeders)
        ? globalMaxSeeders
        : Math.max(0, Math.round(rule.max_seeders));
    if (effectiveMaxSeeders !== null && effectiveMaxSeeders < effectiveMinSeeders) {
      return `站点 ${sid} 的最高做种数不能小于最低做种数（含全局继承值）。`;
    }

    const effectiveMinSizeBytes =
      rule.min_size_gib === "" || !Number.isFinite(rule.min_size_gib)
        ? globalMinSizeBytes
        : Math.max(0, Math.round(rule.min_size_gib * GIB));
    const effectiveMaxSizeBytes =
      rule.max_size_gib === "" || !Number.isFinite(rule.max_size_gib)
        ? globalMaxSizeBytes
        : Math.max(0, Math.round(rule.max_size_gib * GIB));
    if (
      effectiveMinSizeBytes !== null &&
      effectiveMaxSizeBytes !== null &&
      effectiveMaxSizeBytes < effectiveMinSizeBytes
    ) {
      return `站点 ${sid} 的最大体积不能小于最小体积（含全局继承值）。`;
    }
  }
  return null;
}
