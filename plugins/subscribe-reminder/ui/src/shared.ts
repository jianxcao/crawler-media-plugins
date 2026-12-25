import type { PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

export interface TvUpdateItem {
  media_id: string;
  subscribe_id: string;
  title: string;
  year: number | null;
  season: number;
  episode_numbers: number[];
  episode_label: string;
  episode_names: string[];
  air_date: string;
}

export interface MovieUpdateItem {
  media_id: string;
  subscribe_id: string;
  title: string;
  year: number | null;
  release_date: string;
}

export interface UpcomingItem {
  date: string;
  kind: "tv" | "movie";
  media_id: string;
  subscribe_id: string;
  title: string;
  year: number | null;
  label: string;
  detail: string;
}

export interface NotifyResult {
  sent: boolean;
  batch_count: number;
  reason: string | null;
}

export interface ReminderSummary {
  today: string;
  updated_at_ms: number;
  notify_hour: number;
  notify_enabled: boolean;
  upcoming_days: number;
  today_tv: TvUpdateItem[];
  today_movie: MovieUpdateItem[];
  upcoming: UpcomingItem[];
  last_notified_date: string | null;
  last_notify_count: number;
  last_run_ms: number;
  error_count: number;
  notify_result?: NotifyResult | null;
}

export function formatTitle(title: string, year: number | null): string {
  return year ? `${title} (${year})` : title;
}

export function formatTime(ms: number): string {
  if (!ms) return "尚未刷新";
  return new Date(ms).toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export async function fetchSummary(host: PluginHostSDK): Promise<ReminderSummary> {
  const res = await host.endpoint.request("/summary", { method: "GET" });
  return res as unknown as ReminderSummary;
}

export async function refreshSchedule(
  host: PluginHostSDK,
  sendNotify: boolean,
): Promise<ReminderSummary> {
  const res = await host.endpoint.request("/refresh", {
    method: "POST",
    body: { send_notify: sendNotify },
  });
  return res as unknown as ReminderSummary;
}
