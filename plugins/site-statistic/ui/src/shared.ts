import type { PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

export interface SiteRowSummary {
  site_id: string;
  name: string;
  updated_day: string;
  prev_day: string | null;
  username: string | null;
  user_level: string | null;
  uploaded: number | null;
  downloaded: number | null;
  upload_delta: number | null;
  download_delta: number | null;
  upload_approximate: boolean;
  download_approximate: boolean;
  ratio: number | null;
  bonus: number | null;
  seeding: number | null;
  seeding_size: number | null;
  error: string | null;
}

export interface PrecisionWarning {
  site_id: string;
  name: string;
  field: string;
  prev_day: string;
  current_day: string;
  delta_bytes: number;
  text: string;
}

export interface TrendPoint {
  date: string;
  upload_delta: number;
  download_delta: number;
}

export interface NotifyResult {
  sent: boolean;
  mode: string;
  reason: string | null;
}

export interface SummaryResponse {
  today: string;
  data_date_label: string;
  dashboard_type: "today" | "total" | "all";
  notify_type: "" | "inc" | "all";
  total_uploaded: number;
  total_downloaded: number;
  total_seeding: number;
  total_seeding_size: number;
  today_upload_delta: number;
  today_download_delta: number;
  upload_approximate: boolean;
  download_approximate: boolean;
  precision_note: string | null;
  precision_warnings: PrecisionWarning[];
  sites: SiteRowSummary[];
  trend: TrendPoint[];
  last_notify: { date: string; notify_type: string; fingerprint: string; sent_at_ms: number } | null;
  notify_result?: NotifyResult | null;
}

export const CHART_COLORS = [
  "#22c55e",
  "#3b82f6",
  "#f59e0b",
  "#ef4444",
  "#8b5cf6",
  "#06b6d4",
  "#ec4899",
  "#84cc16",
];

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return "—";
  const units = ["B", "KB", "MB", "GB", "TB", "PB"];
  let value = Math.max(0, bytes);
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }
  return idx === 0 ? `${Math.round(value)} B` : `${value.toFixed(2)} ${units[idx]}`;
}

export function formatTraffic(
  bytes: number | null | undefined,
  approximate = false,
  isIncrement = false,
): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return "—";
  if (approximate && isIncrement && bytes === 0) return "≈ 读数未变";
  return `${approximate ? "≈ " : ""}${formatBytes(bytes)}`;
}

export function formatBonus(bonus: number | null | undefined): string {
  if (bonus === null || bonus === undefined || !Number.isFinite(bonus)) return "—";
  return bonus.toLocaleString("zh-CN", { minimumFractionDigits: 1, maximumFractionDigits: 1 });
}

export async function fetchSummary(host: PluginHostSDK): Promise<SummaryResponse> {
  const res = await host.endpoint.request("/summary", { method: "GET" });
  return res as unknown as SummaryResponse;
}

export async function refreshStats(
  host: PluginHostSDK,
  body: { site_id?: string; send_notify?: boolean },
): Promise<SummaryResponse> {
  const res = await host.endpoint.request("/refresh", { method: "POST", body });
  return res as unknown as SummaryResponse;
}
