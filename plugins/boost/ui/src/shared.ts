export type FreeMode = "2x_free" | "free" | "any";

export type BoostCategory =
  | "tv"
  | "movie"
  | "anime"
  | "documentary"
  | "music"
  | "other"
  | "game"
  | "av";

export const CORE_CATEGORY_OPTIONS: ReadonlyArray<{ id: BoostCategory; label: string }> = [
  { id: "tv", label: "TV" },
  { id: "movie", label: "电影" },
  { id: "anime", label: "动漫" },
  { id: "documentary", label: "纪录片" },
  { id: "music", label: "音乐" },
  { id: "other", label: "其他" },
];

export const EXTRA_CATEGORY_OPTIONS: ReadonlyArray<{ id: BoostCategory; label: string }> = [
  { id: "game", label: "游戏" },
  { id: "av", label: "成人" },
];

export const ALL_CATEGORY_OPTIONS: ReadonlyArray<{ id: BoostCategory; label: string }> = [
  ...CORE_CATEGORY_OPTIONS,
  ...EXTRA_CATEGORY_OPTIONS,
];

export const FREE_MODE_OPTIONS: ReadonlyArray<{ value: FreeMode; label: string }> = [
  { value: "2x_free", label: "仅 2xFree" },
  { value: "free", label: "免费 (Free / 2xFree)" },
  { value: "any", label: "全部（不限促销）" },
];

export interface BoostTaskDto {
  handle: string;
  task_id: string;
  quota_key: string;
  downloader_id: string;
  site_id?: string | null;
  info_hash: string;
  state: string;
  title?: string | null;
  progress_permille?: number | null;
  downloaded_bytes?: number | null;
  ratio?: number | null;
  upload_speed?: number | null;
  download_speed?: number | null;
  seeding_secs?: number | null;
  added_at?: number | null;
  completed_at?: number | null;
  last_activity_at?: number | null;
  category?: string | null;
  tags?: string[] | null;
  task_bytes: number;
  retained_bytes: number;
  uploaded_bytes: number;
  hr_protected?: boolean | null;
  hold_until?: number | null;
  free_until?: number | null;
  protection_state: string;
  transfer_active: boolean;
  library_referenced: boolean;
  observed_at: number;
  revision: number;
}

export interface BoostReservationDto {
  handle: string;
  operation_id: string;
  quota_key: string;
  downloader_id: string;
  site_id?: string | null;
  info_hash?: string | null;
  reserved_bytes: number;
  stage: string;
  expires_at?: number | null;
  revision: number;
}

export interface BoostLastCycleDto {
  dry_run?: boolean;
  added?: number;
  skipped_disk?: number;
  skipped_quota?: number;
  reconciled_tasks?: number;
  evicted_tasks?: number;
  cleaned_files_tasks?: number;
  observed_at?: number;
}

export interface BoostFullSnapshot {
  revision: string | number;
  used_bytes: number | null;
  reserved_bytes: number | null;
  retained_file_bytes: number | null;
  reservations?: BoostReservationDto[];
  tasks?: BoostTaskDto[];
  last_cycle?: BoostLastCycleDto | null;
  disk: {
    available_bytes?: number | null;
    observed_at?: string | number | null;
    status: string;
  };
}

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return "-";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let val = bytes / 1024;
  let idx = 0;
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024;
    idx += 1;
  }
  return `${val.toFixed(val >= 100 ? 0 : 2)} ${units[idx]}`;
}

export function formatSpeed(bytesPerSec: number | null | undefined): string {
  if (bytesPerSec === null || bytesPerSec === undefined || !Number.isFinite(bytesPerSec)) {
    return "-";
  }
  return `${formatBytes(bytesPerSec)}/s`;
}

export function formatRatio(task: BoostTaskDto): string {
  if (typeof task.ratio === "number" && Number.isFinite(task.ratio)) {
    return task.ratio.toFixed(2);
  }
  const downloaded = task.downloaded_bytes ?? 0;
  if (downloaded > 0) {
    return (task.uploaded_bytes / downloaded).toFixed(2);
  }
  return task.uploaded_bytes > 0 ? "∞" : "0.00";
}

export function toMillis(ts: number | null | undefined): number | null {
  if (ts === null || ts === undefined || !Number.isFinite(ts) || ts <= 0) return null;
  return ts > 1e12 ? ts : ts * 1000;
}

export function formatCountdown(ts: number | null | undefined, nowMs = Date.now()): string {
  const targetMs = toMillis(ts);
  if (targetMs === null) return "-";
  const diffSecs = Math.floor((targetMs - nowMs) / 1000);
  if (diffSecs <= 0) return "已到期";
  const days = Math.floor(diffSecs / 86400);
  const hours = Math.floor((diffSecs % 86400) / 3600);
  const mins = Math.floor((diffSecs % 3600) / 60);
  if (days > 0) return `剩余 ${days}d ${hours}h`;
  if (hours > 0) return `剩余 ${hours}h ${mins}m`;
  return `剩余 ${Math.max(1, mins)}m`;
}

export function formatTimestamp(ts: number | null | undefined): string {
  const ms = toMillis(ts);
  if (ms === null) return "-";
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return "-";
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())} ${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}`;
}

export function protectionTone(state: string): "ok" | "warn" | "danger" | "neutral" {
  switch (state) {
    case "eligible":
      return "ok";
    case "hr-protected":
    case "hold-protected":
    case "active-transfer":
    case "library-referenced":
      return "warn";
    case "blocked":
      return "danger";
    default:
      return "neutral";
  }
}

export function protectionLabel(state: string): string {
  switch (state) {
    case "eligible":
      return "可淘汰";
    case "hr-protected":
      return "H&R 保护";
    case "hold-protected":
      return "保种期内";
    case "active-transfer":
      return "整理转移中";
    case "library-referenced":
      return "媒体库引用";
    case "blocked":
      return "禁止清理";
    default:
      return state || "未知";
  }
}

export function parseCycleSummary(raw: string | null | undefined): BoostLastCycleDto | null {
  if (!raw || !raw.trim()) return null;
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return null;
    return parsed as BoostLastCycleDto;
  } catch {
    return null;
  }
}
