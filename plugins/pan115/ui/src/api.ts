import type { QueueStats, UploadStatus } from "./uploadStatus";
import type { Json, PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

export type PlayMode = "redirect" | "proxy";
export type StrmSyncMode = "fast" | "tree" | "cache" | "api" | "db";

export function strmModeLabel(mode: string): string {
  switch (mode) {
    case "fast":
      return "超快速迭代";
    case "tree":
      return "目录树导出";
    case "api":
      return "逐层迭代·实时";
    case "db":
      return "仅本地缓存";
    case "cache":
    default:
      return "逐层迭代·缓存";
  }
}

export function strmModeHint(mode: string): string {
  switch (mode) {
    case "fast":
      return "推荐：Cookie 走 downfolders + 全量文件两阶段；Open API 走扁平递归文件列表并批量写入缓存，生成 pick_code 直连 .strm。";
    case "tree":
      return "超大库极速：仅支持 Cookie 通道且需指定子目录，通过导出 UTF-16 目录树生成（临时文件自动清理）；无缓存的条目播放时走签名路径反查。";
    case "api":
      return "强制实时逐级目录树递归遍历，忽略本地目录缓存，适合校验目录完整性。";
    case "db":
      return "零 API 请求，仅基于本地已缓存目录数据库快速生成 .strm。";
    case "cache":
    default:
      return "逐级目录树递归遍历，优先复用未过期的本地目录缓存。";
  }
}

export interface LibraryUploadRule {
  library_id: string;
  enabled: boolean;
  target_dir: string;
  delete_local: boolean;
  min_size_bytes: number;
}

export interface StrmMappingRule {
  id: string;
  name: string;
  enabled: boolean;
  cloud_cid: string;
  cloud_dir: string;
  library_id: string;
  root_id: string;
  target_subdir: string;
  output_dir: string;
  keep_cloud_prefix: boolean;
  mode: StrmSyncMode;
  jump_dirs: string[];
  download_subtitles: boolean;
  skip_existing_strm: boolean;
  prune_stale: boolean;
  schedule_enabled: boolean;
  interval_minutes: number;
  life_event_sync: boolean;
}

export interface CheckInConfig {
  enabled: boolean;
  hour: number;
}

export interface LifeEventsConfig {
  enabled: boolean;
  app: string;
  poll_interval_secs: number;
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
    dir_cache_ttl_secs: number;
    media_exts: string[];
    subtitle_exts: string[];
    delete_guard_ratio: number;
    jump_dirs: string[];
    download_subtitles: boolean;
    skip_existing_strm: boolean;
  };
  strm_mappings: StrmMappingRule[];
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
  can_share: boolean;
  can_offline: boolean;
  checkin_note: string;
  life_events_note: string;
}

export interface SpaceInfo {
  total_bytes: number;
  used_bytes: number;
  remain_bytes: number;
  user_name: string;
  vip: boolean;
  source: string;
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
  runtime_mode: "standalone" | "host";
  suggested_public_base_url: string;
  capabilities: CapabilitySummary;
  config: Pan115ConfigSummary;
  library_roots: LibraryRoots[];
  writable_dirs: string[];
  stats: {
    catalog_entries: number;
    pending_actions: number;
    queue_stats: QueueStats;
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

export interface CloudListResponse {
  source: "cache" | "remote" | "db";
  synced_at: number;
  stale_ttl_secs?: number;
  items: CloudEntry[];
}

export interface PlayUrlResponse {
  pick_code: string;
  url: string;
  redirect_url: string;
  proxy_url: string;
}

export interface ShareFile {
  file_id: string;
  file_name: string;
  file_size: number;
  is_dir: boolean;
}

export interface OfflineTaskResult {
  url: string;
  ok: boolean;
  message: string;
}

export interface UploadJobRecord {
  id: string;
  event_id: string;
  library_id: string;
  root_id: string;
  file_id: string | null;
  file_revision: number | null;
  source_version: string | null;
  cloud_parent_id: string;
  cloud_name: string;
  content_sha1: string;
  relative_path: string;
  local_path: string;
  target_dir: string;
  status: UploadStatus;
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
  qrcode_url: string;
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

export function fetchRawCookie(host: PluginHostSDK): Promise<{ cookie: string }> {
  return req(host, "/admin/auth/cookie/raw");
}

export async function copyToClipboard(text: string): Promise<boolean> {
  if (!text) return false;
  try {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // fall through to execCommand fallback
  }
  try {
    const el = document.createElement("textarea");
    el.value = text;
    el.setAttribute("readonly", "");
    el.style.position = "fixed";
    el.style.top = "-9999px";
    el.style.opacity = "0";
    document.body.appendChild(el);
    el.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(el);
    return ok;
  } catch {
    return false;
  }
}

export function startOpenQr(host: PluginHostSDK, appId?: string): Promise<OpenQrSession> {
  return req(host, "/admin/auth/open/qr/start", {
    method: "POST",
    body: appId ? { app_id: appId } : {},
  });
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
  options: { force?: boolean; source?: "db" } = {},
): Promise<CloudListResponse> {
  const query: Record<string, string> = { cid, parent_path: parentPath };
  if (options.force) query.force = "true";
  if (options.source) query.source = options.source;
  return req(host, "/admin/cloud/list", { query });
}

export function searchCloud(
  host: PluginHostSDK,
  q: string,
  limit = 100,
): Promise<{ items: CloudEntry[] }> {
  return req(host, "/admin/cloud/search", { query: { q, limit: String(limit) } });
}

export function fetchPlayUrl(host: PluginHostSDK, pickCode: string): Promise<PlayUrlResponse> {
  return req(host, "/admin/cloud/play-url", { query: { pick_code: pickCode } });
}

export function createCloudDir(
  host: PluginHostSDK,
  path: string,
  parentCid = "",
): Promise<{ ok: boolean; cid: string }> {
  return req(host, "/admin/cloud/mkdir", { method: "POST", body: { path, parent_cid: parentCid } });
}

export function renameCloud(
  host: PluginHostSDK,
  fileId: string,
  newName: string,
): Promise<{ ok: boolean }> {
  return req(host, "/admin/cloud/rename", { method: "POST", body: { file_id: fileId, new_name: newName } });
}

export function moveCloud(
  host: PluginHostSDK,
  fileIds: string[],
  toCid: string,
  fromCid = "",
): Promise<{ ok: boolean }> {
  return req(host, "/admin/cloud/move", {
    method: "POST",
    body: { file_ids: fileIds, to_cid: toCid, from_cid: fromCid },
  });
}

export function copyCloud(
  host: PluginHostSDK,
  fileIds: string[],
  toCid: string,
): Promise<{ ok: boolean }> {
  return req(host, "/admin/cloud/copy", { method: "POST", body: { file_ids: fileIds, to_cid: toCid } });
}

export function deleteCloud(
  host: PluginHostSDK,
  fileIds: string[],
  parentCid = "",
): Promise<{ ok: boolean }> {
  return req(host, "/admin/cloud/delete", {
    method: "POST",
    body: { file_ids: fileIds, parent_cid: parentCid },
  });
}

export function fetchCloudSpace(host: PluginHostSDK): Promise<SpaceInfo> {
  return req(host, "/admin/cloud/space");
}

export function clearLinkCache(host: PluginHostSDK): Promise<{ ok: boolean }> {
  return req(host, "/admin/cloud/refresh-cache", { method: "POST", body: {} });
}

export function invalidateCloudCache(
  host: PluginHostSDK,
  options: { cid?: string; clear_all?: boolean } = {},
): Promise<{ ok: boolean }> {
  return req(host, "/admin/cloud/cache/invalidate", { method: "POST", body: options });
}

export function listShare(
  host: PluginHostSDK,
  shareUrl: string,
  parentCid = "",
): Promise<{ items: ShareFile[] }> {
  return req(host, "/admin/share/list", {
    method: "POST",
    body: { share_url: shareUrl, parent_cid: parentCid },
  });
}

export function saveShare(
  host: PluginHostSDK,
  shareUrl: string,
  targetCid: string,
  fileIds: string[],
): Promise<{ ok: boolean; saved: number }> {
  return req(host, "/admin/share/save", {
    method: "POST",
    body: { share_url: shareUrl, target_cid: targetCid, file_ids: fileIds },
  });
}

export function addOfflineUrls(
  host: PluginHostSDK,
  targetCid: string,
  urls: string[],
): Promise<{ ok: boolean; results: OfflineTaskResult[] }> {
  return req(host, "/admin/offline/add", {
    method: "POST",
    body: { target_cid: targetCid, urls },
  });
}

export function fetchUploads(host: PluginHostSDK): Promise<{ items: UploadJobRecord[] }> {
  return req(host, "/admin/uploads");
}

export function fetchStrmTasks(host: PluginHostSDK): Promise<{ items: StrmTaskRecord[] }> {
  return req(host, "/admin/strm/tasks");
}

export function fetchStrmTask(host: PluginHostSDK, id: string): Promise<StrmTaskRecord> {
  return req(host, `/admin/strm/tasks/${encodeURIComponent(id)}`);
}

export function generateStrm(
  host: PluginHostSDK,
  body: {
    mode: StrmSyncMode;
    cloud_cid: string;
    cloud_dir: string;
    output_dir: string;
    library_id?: string;
    prune_stale: boolean;
    keep_cloud_prefix?: boolean;
    jump_dirs?: string[];
    download_subtitles?: boolean;
    skip_existing_strm?: boolean;
  },
): Promise<StrmTaskRecord> {
  return req(host, "/admin/strm/generate", { method: "POST", body });
}

export function runStrmMapping(
  host: PluginHostSDK,
  id: string,
  mode?: StrmSyncMode,
): Promise<StrmTaskRecord> {
  return req(host, `/admin/strm/mappings/${encodeURIComponent(id)}/run`, {
    method: "POST",
    body: mode ? { mode } : {},
  });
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

export function enableLifeEvents(host: PluginHostSDK): Promise<{ ok: boolean; enabled?: boolean }> {
  return req(host, "/admin/life-events/enable", { method: "POST", body: {} });
}

export function disableLifeEvents(host: PluginHostSDK): Promise<{ ok: boolean; enabled?: boolean }> {
  return req(host, "/admin/life-events/disable", { method: "POST", body: {} });
}

export function pollLifeEvents(
  host: PluginHostSDK,
): Promise<{ fetched: number; inserted: number; last_event_id: number; triggered_strm_sync: boolean }> {
  return req(host, "/admin/life-events/poll", { method: "POST", body: {} });
}

export function isMediaFile(name: string, exts?: string[]): boolean {
  const idx = name.lastIndexOf(".");
  if (idx <= 0 || idx === name.length - 1) return false;
  const ext = name.slice(idx + 1).toLowerCase();
  const list = exts && exts.length > 0 ? exts : ["mkv", "mp4", "avi", "mov", "ts", "m2ts", "webm", "iso"];
  return list.includes(ext);
}

export function previewMappedPath(
  cloudDir: string,
  targetBase: string,
  keepCloudPrefix: boolean,
): string {
  const cleanCloud = `/${cloudDir.trim().replace(/^\/+|\/+$/g, "")}`;
  const sampleRel = "电影示例/Demo.mkv";
  const cleanTarget = targetBase.trim().replace(/\/+$/, "") || "/test";
  if (keepCloudPrefix) {
    const prefix = cleanCloud === "/" ? "" : cleanCloud;
    return `${cleanTarget}${prefix}/${sampleRel.replace(/\.mkv$/, ".strm")}`;
  }
  return `${cleanTarget}/${sampleRel.replace(/\.mkv$/, ".strm")}`;
}

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB", "PB"];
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
  return d.toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function lifeEventLabel(type: number): string {
  switch (type) {
    case 2:
      return "上传文件";
    case 6:
      return "移动文件";
    case 14:
      return "接收文件";
    case 17:
      return "新建目录";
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

export interface PluginLogField {
  key: string;
  value: string;
}

export interface PluginLogEntry {
  id: number;
  ts_ms: number;
  level: string;
  target: string;
  message: string;
  fields: PluginLogField[];
}

export interface PluginLogsResponse {
  items: PluginLogEntry[];
  total: number;
  latest_id: number;
}

export function fetchPluginLogs(
  host: PluginHostSDK,
  options: { limit?: number; level?: string; q?: string } = {},
): Promise<PluginLogsResponse> {
  const query: Record<string, string> = {};
  if (options.limit) query.limit = String(options.limit);
  if (options.level && options.level !== "ALL") query.level = options.level;
  if (options.q && options.q.trim()) query.q = options.q.trim();
  return req(host, "/admin/logs", { query });
}

export function clearPluginLogs(host: PluginHostSDK): Promise<{ ok: boolean }> {
  return req(host, "/admin/logs/clear", { method: "POST", body: {} });
}

export function fetchPluginLogLevel(host: PluginHostSDK): Promise<{ level: string }> {
  return req(host, "/admin/logs/level");
}

export function setPluginLogLevel(
  host: PluginHostSDK,
  level: "debug" | "info" | "warn" | "error",
): Promise<{ ok: boolean; level: string }> {
  return req(host, "/admin/logs/level", { method: "PUT", body: { level } });
}
