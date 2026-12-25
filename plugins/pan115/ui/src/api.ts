import type { Json, PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

export type PlayMode = "redirect" | "proxy";

export interface LibraryUploadRule {
  library_id: string;
  enabled: boolean;
  target_dir: string;
  delete_local: boolean;
  min_size_bytes: number;
}

export interface CheckInConfig {
  enabled: boolean;
  hour: number;
}

export interface LifeEventsConfig {
  enabled: boolean;
  app: string;
  poll_interval_secs: number;
  sync_cloud_dir: string;
  sync_library_id: string;
  sync_root_id: string;
  strm_output_dir: string;
}

export interface Pan115ConfigSummary {
  has_cookie: boolean;
  cookie_preview: string;
  qr_app: string;
  open_app_id: string;
  has_open_tokens: boolean;
  open_token_expires_at: number;
  strm: {
    public_base_url: string;
    play_mode: PlayMode;
    has_sign_secret: boolean;
    link_cache_ttl_secs: number;
    media_exts: string[];
    subtitle_exts: string[];
    delete_guard_ratio: number;
  };
  upload_rules: LibraryUploadRule[];
  checkin: CheckInConfig;
  life_events: LifeEventsConfig;
  qps: number;
}

export interface CapabilitySummary {
  has_cookie: boolean;
  has_open_api: boolean;
  can_upload: boolean;
  can_download: boolean;
  can_browse: boolean;
  can_checkin: boolean;
  can_life_events: boolean;
  checkin_note: string;
  life_events_note: string;
}

export interface LibraryRootEntry {
  root_id: string;
  path: string;
}

export interface LibraryRoots {
  library_id: string;
  name: string;
  roots: LibraryRootEntry[];
}

export interface CheckInRecord {
  id: number;
  day_key: string;
  status: string;
  message: string;
  created_at: number;
}

export interface OverviewResponse {
  version: string;
  plugin_id: string;
  capabilities: CapabilitySummary;
  config: Pan115ConfigSummary;
  library_roots: LibraryRoots[];
  writable_dirs: string[];
  stats: {
    catalog_entries: number;
    pending_actions: number;
    recent_uploads: number;
    last_checkin: CheckInRecord | null;
    life_event_cursor: number;
    life_event_last_poll_at: number;
  };
}

export interface CloudEntry {
  file_id: string;
  parent_id: string;
  name: string;
  path: string;
  is_dir: boolean;
  size: number;
  sha1: string;
  pick_code: string;
  updated_at: number;
}

export interface UploadJobRecord {
  id: string;
  event_id: string;
  library_id: string;
  root_id: string;
  relative_path: string;
  local_path: string;
  target_dir: string;
  status: string;
  progress_pct: number;
  size_bytes: number;
  cloud_file_id: string;
  pick_code: string;
  strm_url: string;
  delete_local: boolean;
  rapid_hit: boolean;
  error: string | null;
  created_at: number;
  updated_at: number;
}

export interface StrmTaskRecord {
  id: string;
  mode: string;
  cloud_dir: string;
  output_dir: string;
  status: string;
  total_files: number;
  written_files: number;
  deleted_files: number;
  error: string | null;
  created_at: number;
  updated_at: number;
}

export interface LifeEventItem {
  event_id: number;
  event_type: number;
  file_id: string;
  parent_id: string;
  file_name: string;
  pick_code: string;
  update_time: number;
  raw_date: string;
  synced_at: number;
}

export interface QrAppOption {
  app: string;
  label: string;
}

export interface CookieQrSession {
  app: string;
  uid: string;
  time: number;
  sign: string;
  qrcode: string;
  qrcode_url: string;
}

export interface OpenQrSession {
  uid: string;
  time: number;
  sign: string;
  qrcode: string;
}

async function req<T>(
  host: PluginHostSDK,
  path: string,
  options: { method?: "GET" | "POST" | "PUT"; query?: Record<string, string>; body?: unknown } = {},
): Promise<T> {
  const res = await host.endpoint.request(path, {
    method: options.method ?? "GET",
    query: options.query,
    body: options.body as Json | undefined,
  });
  return res as unknown as T;
}

export function fetchOverview(host: PluginHostSDK): Promise<OverviewResponse> {
  return req(host, "/admin/overview");
}

export function updateConfig(
  host: PluginHostSDK,
  patch: Record<string, unknown>,
): Promise<Pan115ConfigSummary> {
  return req(host, "/admin/config", { method: "PUT", body: patch });
}

export function fetchCookieQrApps(host: PluginHostSDK): Promise<{ apps: QrAppOption[] }> {
  return req(host, "/admin/auth/cookie/apps");
}

export function startCookieQr(host: PluginHostSDK, app: string): Promise<CookieQrSession> {
  return req(host, "/admin/auth/cookie/qr/start", { method: "POST", body: { app } });
}

export function pollCookieQr(
  host: PluginHostSDK,
  uid: string,
  time: number,
  sign: string,
): Promise<{ status: number; msg: string }> {
  return req(host, "/admin/auth/cookie/qr/status", {
    query: { uid, time: String(time), sign },
  });
}

export function exchangeCookieQr(
  host: PluginHostSDK,
  uid: string,
  app: string,
): Promise<{ ok: boolean; capabilities: CapabilitySummary }> {
  return req(host, "/admin/auth/cookie/qr/exchange", { method: "POST", body: { uid, app } });
}

export function setManualCookie(
  host: PluginHostSDK,
  cookie: string,
): Promise<{ ok: boolean; capabilities: CapabilitySummary }> {
  return req(host, "/admin/auth/cookie/set", { method: "POST", body: { cookie } });
}

export function startOpenQr(host: PluginHostSDK): Promise<OpenQrSession> {
  return req(host, "/admin/auth/open/qr/start", { method: "POST", body: {} });
}

export function pollOpenQr(
  host: PluginHostSDK,
  uid: string,
  time: number,
  sign: string,
): Promise<{ status: number; msg: string }> {
  return req(host, "/admin/auth/open/qr/status", {
    query: { uid, time: String(time), sign },
  });
}

export function exchangeOpenQr(
  host: PluginHostSDK,
  uid: string,
): Promise<{ ok: boolean; expires_at: number; capabilities: CapabilitySummary }> {
  return req(host, "/admin/auth/open/qr/exchange", { method: "POST", body: { uid } });
}

export function refreshOpenToken(host: PluginHostSDK): Promise<{ ok: boolean; expires_at: number }> {
  return req(host, "/admin/auth/open/refresh", { method: "POST", body: {} });
}

export function listCloud(
  host: PluginHostSDK,
  cid: string,
  parentPath: string,
  source: "api" | "db",
): Promise<{ source: string; items: CloudEntry[] }> {
  return req(host, "/admin/cloud/list", { query: { cid, parent_path: parentPath, source } });
}

export function createCloudDir(host: PluginHostSDK, path: string): Promise<{ ok: boolean; cid: string }> {
  return req(host, "/admin/cloud/mkdir", { method: "POST", body: { path } });
}

export function clearLinkCache(host: PluginHostSDK): Promise<{ ok: boolean }> {
  return req(host, "/admin/cloud/refresh-cache", { method: "POST", body: {} });
}

export function fetchUploads(host: PluginHostSDK): Promise<{ items: UploadJobRecord[] }> {
  return req(host, "/admin/uploads");
}

export function fetchStrmTasks(host: PluginHostSDK): Promise<{ items: StrmTaskRecord[] }> {
  return req(host, "/admin/strm/tasks");
}

export function generateStrm(
  host: PluginHostSDK,
  body: {
    mode: "api" | "db";
    cloud_cid: string;
    cloud_dir: string;
    output_dir: string;
    library_id?: string;
    prune_stale: boolean;
  },
): Promise<StrmTaskRecord> {
  return req(host, "/admin/strm/generate", { method: "POST", body });
}

export function fetchCheckinStatus(host: PluginHostSDK): Promise<{
  supported: boolean;
  note: string;
  config: CheckInConfig;
  latest: CheckInRecord | null;
  history: CheckInRecord[];
}> {
  return req(host, "/admin/checkin/status");
}

export function runCheckinNow(
  host: PluginHostSDK,
): Promise<{ already_signed: boolean; signed: boolean; message: string }> {
  return req(host, "/admin/checkin/run", { method: "POST", body: {} });
}

export function fetchLifeEventsStatus(host: PluginHostSDK): Promise<{
  supported: boolean;
  note: string;
  config: LifeEventsConfig;
  last_event_id: number;
  last_poll_at: number;
}> {
  return req(host, "/admin/life-events/status");
}

export function fetchLifeEventsList(host: PluginHostSDK): Promise<{ items: LifeEventItem[] }> {
  return req(host, "/admin/life-events/list");
}

export function enableLifeEvents(host: PluginHostSDK): Promise<{ ok: boolean }> {
  return req(host, "/admin/life-events/enable", { method: "POST", body: {} });
}

export function pollLifeEvents(
  host: PluginHostSDK,
): Promise<{ fetched: number; inserted: number; last_event_id: number; triggered_strm_sync: boolean }> {
  return req(host, "/admin/life-events/poll", { method: "POST", body: {} });
}

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let val = bytes;
  let i = 0;
  while (val >= 1024 && i < units.length - 1) {
    val /= 1024;
    i += 1;
  }
  return i === 0 ? `${Math.round(val)} B` : `${val.toFixed(2)} ${units[i]}`;
}

export function formatTs(ms: number): string {
  if (!ms || ms <= 0) return "—";
  const d = new Date(ms < 10_000_000_000 ? ms * 1000 : ms);
  return d.toLocaleString("zh-CN");
}

export function lifeEventLabel(type: number): string {
  switch (type) {
    case 2:
      return "上传文件";
    case 6:
      return "移动文件";
    case 14:
      return "接收文件";
    case 18:
      return "复制目录";
    case 20:
      return "目录重命名";
    case 22:
      return "删除文件";
    case 23:
      return "复制文件";
    case 24:
      return "文件重命名";
    default:
      return `事件 #${type}`;
  }
}
