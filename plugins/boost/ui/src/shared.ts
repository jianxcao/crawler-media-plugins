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
  { id: "tv", label: "剧集" },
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
  skipped_disk?: boolean;
  skipped_quota?: boolean;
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

export type StatusTone = "ok" | "warn" | "danger" | "neutral";

export function diskStatusLabel(status: string): string {
  switch (status) {
    case "available":
    case "ok":
      return "可用";
    case "degraded":
      return "降级";
    case "unavailable":
      return "不可用";
    default:
      return status || "未知";
  }
}

export function diskStatusTone(status: string): StatusTone {
  switch (status) {
    case "available":
    case "ok":
      return "ok";
    case "unavailable":
      return "danger";
    case "degraded":
      return "warn";
    default:
      return "warn";
  }
}

export function taskStateLabel(state: string): string {
  switch (state) {
    case "downloading":
      return "下载中";
    case "seeding":
      return "做种中";
    case "paused":
      return "已暂停";
    case "retained_only":
      return "仅保留文件";
    case "cleanup_planned":
      return "待清理";
    case "cleaned":
      return "已清理";
    default:
      return state || "未知";
  }
}

export function reservationStageLabel(stage: string): string {
  switch (stage) {
    case "tentative":
      return "预占中";
    case "final":
      return "已确认";
    case "unknown_held":
      return "待核验";
    default:
      return stage || "未知";
  }
}

export function protectionTone(state: string): StatusTone {
  switch (state) {
    case "protected":
    case "hr-protected":
    case "hold-protected":
    case "active-transfer":
    case "library-referenced":
      return "warn";
    case "blocked":
      return "danger";
    case "eligible":
    case "unknown":
    default:
      return "neutral";
  }
}

export function protectionLabel(state: string): string {
  switch (state) {
    case "protected":
      return "受保护";
    case "unknown":
      return "待确认";
    case "eligible":
      return "可淘汰";
    case "blocked":
      return "已阻断";
    case "hr-protected":
      return "H&R 保护";
    case "hold-protected":
      return "保种期内";
    case "active-transfer":
      return "整理转移中";
    case "library-referenced":
      return "媒体库引用";
    default:
      return state || "待确认";
  }
}

export function protectionDetailBadges(
  row: BoostTaskDto,
  nowMs = Date.now(),
): Array<{ key: string; label: string; tone: StatusTone }> {
  const badges: Array<{ key: string; label: string; tone: StatusTone }> = [];
  if (row.hr_protected) {
    badges.push({ key: "hr", label: "H&R 保护", tone: "warn" });
  }
  const holdMs = toMillis(row.hold_until);
  if (holdMs !== null && holdMs > nowMs) {
    badges.push({ key: "hold", label: "保种期内", tone: "warn" });
  }
  if (row.library_referenced) {
    badges.push({ key: "library", label: "媒体库引用", tone: "warn" });
  }
  if (row.transfer_active) {
    badges.push({ key: "transfer", label: "整理转移中", tone: "warn" });
  }
  return badges;
}
