import "./style.css";

import { useCallback, useEffect, useRef, useState } from "react";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatBadge, StatusPill } from "@crawler-media/plugin-ui-kit";

import {
  type CheckInRecord,
  type CloudEntry,
  type CookieQrSession,
  type LifeEventItem,
  type OfflineTaskResult,
  type OpenQrSession,
  type OverviewResponse,
  type PlayUrlResponse,
  type QrAppOption,
  type ShareFile,
  type StrmSyncMode,
  type StrmTaskRecord,
  type UploadJobRecord,
  addOfflineUrls,
  clearLinkCache,
  copyCloud,
  createCloudDir,
  deleteCloud,
  enableLifeEvents,
  exchangeCookieQr,
  exchangeOpenQr,
  fetchCheckinStatus,
  fetchCookieQrApps,
  fetchLifeEventsList,
  fetchLifeEventsStatus,
  fetchOverview,
  fetchPlayUrl,
  fetchStrmTasks,
  fetchUploads,
  formatBytes,
  formatTs,
  generateStrm,
  invalidateCloudCache,
  lifeEventLabel,
  listCloud,
  listShare,
  moveCloud,
  pollCookieQr,
  pollLifeEvents,
  pollOpenQr,
  refreshOpenToken,
  renameCloud,
  runCheckinNow,
  saveShare,
  searchCloud,
  setManualCookie,
  startCookieQr,
  startOpenQr,
  updateConfig,
} from "./api";

type TabId = "auth" | "cloud" | "share" | "uploads" | "events";

export default function Pan115Page({ host }: PluginSurfaceProps) {
  const [tab, setTab] = useState<TabId>("auth");
  const [overview, setOverview] = useState<OverviewResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  // Auth state
  const [qrApps, setQrApps] = useState<QrAppOption[]>([]);
  const [qrApp, setQrApp] = useState("android");
  const [cookieQr, setCookieQr] = useState<CookieQrSession | null>(null);
  const [cookieQrMsg, setCookieQrMsg] = useState("");
  const [manualCookie, setManualCookieInput] = useState("");
  const [openAppIdInput, setOpenAppIdInput] = useState("");
  const openAppIdLoadedRef = useRef(false);
  const [openQr, setOpenQr] = useState<OpenQrSession | null>(null);
  const [openQrMsg, setOpenQrMsg] = useState("");

  // Cloud & STRM state (DB-first by default)
  const [breadcrumbs, setBreadcrumbs] = useState<Array<{ cid: string; name: string; path: string }>>([
    { cid: "0", name: "根目录", path: "/" },
  ]);
  const [cloudSourceLabel, setCloudSourceLabel] = useState<"cache" | "remote" | "db" | "">("");
  const [cloudSyncedAt, setCloudSyncedAt] = useState(0);
  const [cloudItems, setCloudItems] = useState<CloudEntry[]>([]);
  const [searchText, setSearchText] = useState("");
  const [searchResults, setSearchResults] = useState<CloudEntry[] | null>(null);
  const [playUrlInfo, setPlayUrlInfo] = useState<{ name: string; data: PlayUrlResponse } | null>(null);
  const [newDirName, setNewDirName] = useState("");
  const [strmMode, setStrmMode] = useState<StrmSyncMode>("cache");
  const [strmOutputDir, setStrmOutputDir] = useState("");
  const [strmLibraryId, setStrmLibraryId] = useState("");
  const [strmJumpDirs, setStrmJumpDirs] = useState("");
  const [strmDownloadSubs, setStrmDownloadSubs] = useState(false);
  const [strmSkipExisting, setStrmSkipExisting] = useState(true);
  const [strmPrune, setStrmPrune] = useState(false);
  const [strmTasks, setStrmTasks] = useState<StrmTaskRecord[]>([]);

  // Share & offline state
  const [shareUrl, setShareUrl] = useState("");
  const [shareFiles, setShareFiles] = useState<ShareFile[]>([]);
  const [selectedShareIds, setSelectedShareIds] = useState<string[]>([]);
  const [shareTargetCid, setShareTargetCid] = useState("0");
  const [offlineText, setOfflineText] = useState("");
  const [offlineTargetCid, setOfflineTargetCid] = useState("0");
  const [offlineResults, setOfflineResults] = useState<OfflineTaskResult[]>([]);

  // Uploads state
  const [uploads, setUploads] = useState<UploadJobRecord[]>([]);

  // Check-in & life events state
  const [checkinSupported, setCheckinSupported] = useState(false);
  const [checkinNote, setCheckinNote] = useState("");
  const [checkinHistory, setCheckinHistory] = useState<CheckInRecord[]>([]);
  const [lifeSupported, setLifeSupported] = useState(false);
  const [lifeNote, setLifeNote] = useState("");
  const [lifeCursor, setLifeCursor] = useState(0);
  const [lifeLastPoll, setLifeLastPoll] = useState(0);
  const [lifeItems, setLifeItems] = useState<LifeEventItem[]>([]);

  const curDir = breadcrumbs[breadcrumbs.length - 1] ?? { cid: "0", name: "根目录", path: "/" };

  const loadOverview = useCallback(async () => {
    try {
      const data = await fetchOverview(host);
      setOverview(data);
      if (!openAppIdLoadedRef.current) {
        openAppIdLoadedRef.current = true;
        setOpenAppIdInput(data.config.open_app_id ?? "");
      }
      if (!strmOutputDir && data.writable_dirs.length > 0) {
        setStrmOutputDir(data.writable_dirs[0]);
      }
      if (!strmLibraryId && data.library_roots.length > 0) {
        setStrmLibraryId(data.library_roots[0].library_id);
      }
    } catch (err) {
      setError((err as Error).message || "读取插件概览失败");
    }
  }, [host, strmLibraryId, strmOutputDir]);

  const loadCloud = useCallback(
    async (cid: string, dirPath: string, force = false) => {
      setError(null);
      setSearchResults(null);
      try {
        const res = await listCloud(host, cid, dirPath, { force });
        setCloudItems(res.items);
        setCloudSourceLabel(res.source);
        setCloudSyncedAt(res.synced_at);
      } catch (err) {
        setError((err as Error).message || "读取目录失败");
      }
    },
    [host],
  );

  const loadTabData = useCallback(
    async (active: TabId) => {
      setError(null);
      try {
        if (active === "auth") {
          const apps = await fetchCookieQrApps(host);
          setQrApps(apps.apps);
        } else if (active === "cloud") {
          const [tasksRes] = await Promise.all([
            fetchStrmTasks(host),
            loadCloud(curDir.cid, curDir.path, false),
          ]);
          setStrmTasks(tasksRes.items);
        } else if (active === "uploads") {
          const res = await fetchUploads(host);
          setUploads(res.items);
        } else if (active === "events") {
          const [ci, le, leList] = await Promise.all([
            fetchCheckinStatus(host),
            fetchLifeEventsStatus(host),
            fetchLifeEventsList(host),
          ]);
          setCheckinSupported(ci.supported);
          setCheckinNote(ci.note);
          setCheckinHistory(ci.history);
          setLifeSupported(le.supported);
          setLifeNote(le.note);
          setLifeCursor(le.last_event_id);
          setLifeLastPoll(le.last_poll_at);
          setLifeItems(leList.items);
        }
      } catch (err) {
        setError((err as Error).message || "加载数据失败");
      }
    },
    [curDir.cid, curDir.path, host, loadCloud],
  );

  useEffect(() => {
    void loadOverview();
  }, [loadOverview]);

  useEffect(() => {
    void loadTabData(tab);
  }, [tab, loadTabData]);

  // Cookie QR actions + auto polling
  const handleStartCookieQr = async () => {
    setError(null);
    setCookieQrMsg("正在获取二维码...");
    try {
      const session = await startCookieQr(host, qrApp);
      setCookieQr(session);
      setCookieQrMsg("等待扫码...");
    } catch (err) {
      setError((err as Error).message || "启动扫码失败");
    }
  };

  useEffect(() => {
    if (!cookieQr) return;
    let cancelled = false;
    const sleep = (ms: number) => new Promise((r) => window.setTimeout(r, ms));
    const loop = async () => {
      while (!cancelled) {
        try {
          const st = await pollCookieQr(host, cookieQr.uid, cookieQr.time, cookieQr.sign);
          if (cancelled) return;
          if (st.status === 2) {
            setCookieQrMsg("已确认，正在换取 Cookie...");
            await exchangeCookieQr(host, cookieQr.uid, cookieQr.app);
            if (cancelled) return;
            setCookieQr(null);
            setCookieQrMsg("");
            setNotice("Cookie 扫码授权成功");
            await loadOverview();
            return;
          }
          if (st.status === 1) {
            setCookieQrMsg("已扫码，请在手机 115 App 确认登录");
          } else if (st.status === -1 || st.status === -2) {
            setCookieQrMsg("二维码已过期或已取消，请重新获取");
            return;
          } else {
            setCookieQrMsg(st.msg || "等待扫码...");
          }
        } catch (err) {
          if (cancelled) return;
          setCookieQrMsg((err as Error).message || "轮询状态失败，重试中...");
        }
        await sleep(1200);
      }
    };
    void loop();
    return () => {
      cancelled = true;
    };
  }, [cookieQr, host, loadOverview]);

  const handleSaveManualCookie = async () => {
    if (!manualCookie.trim()) return;
    setError(null);
    try {
      await setManualCookie(host, manualCookie.trim());
      setManualCookieInput("");
      setNotice("Cookie 已保存并生效");
      await loadOverview();
    } catch (err) {
      setError((err as Error).message || "保存 Cookie 失败");
    }
  };

  // Open API App ID + PKCE QR actions + auto polling
  const handleSaveOpenAppId = async () => {
    const trimmed = openAppIdInput.trim();
    if (!trimmed) {
      setError("请先填写 115 Open API 的 Client ID (App ID)");
      return;
    }
    setError(null);
    try {
      await updateConfig(host, { open_app_id: trimmed });
      setNotice("Open API App ID 已保存");
      await loadOverview();
    } catch (err) {
      setError((err as Error).message || "保存 App ID 失败");
    }
  };

  const handleStartOpenQr = async () => {
    const trimmed = openAppIdInput.trim();
    if (!trimmed) {
      setError("请先填写 115 Open API 的 Client ID (App ID)");
      return;
    }
    setError(null);
    setOpenQrMsg("正在发起 PKCE 扫码...");
    try {
      const session = await startOpenQr(host, trimmed);
      setOpenQr(session);
      setOpenQrMsg("等待扫码...");
      await loadOverview();
    } catch (err) {
      setError((err as Error).message || "发起 Open API 扫码失败");
    }
  };

  useEffect(() => {
    if (!openQr) return;
    let cancelled = false;
    const sleep = (ms: number) => new Promise((r) => window.setTimeout(r, ms));
    const loop = async () => {
      while (!cancelled) {
        try {
          const st = await pollOpenQr(host, openQr.uid, openQr.time, openQr.sign);
          if (cancelled) return;
          if (st.status === 2) {
            setOpenQrMsg("已确认，正在换取 Token...");
            await exchangeOpenQr(host, openQr.uid);
            if (cancelled) return;
            setOpenQr(null);
            setOpenQrMsg("");
            setNotice("Open API 扫码授权成功");
            await loadOverview();
            return;
          }
          if (st.status === 1) {
            setOpenQrMsg("已扫码，请在手机 115 App 确认授权");
          } else if (st.status === -1 || st.status === -2) {
            setOpenQrMsg("二维码已过期或已取消，请重新获取");
            return;
          } else {
            setOpenQrMsg(st.msg || "等待扫码...");
          }
        } catch (err) {
          if (cancelled) return;
          setOpenQrMsg((err as Error).message || "轮询状态失败，重试中...");
        }
        await sleep(1200);
      }
    };
    void loop();
    return () => {
      cancelled = true;
    };
  }, [openQr, host, loadOverview]);

  const handleRefreshOpen = async () => {
    setError(null);
    try {
      await refreshOpenToken(host);
      setNotice("Open API Token 已刷新并落盘");
      await loadOverview();
    } catch (err) {
      setError((err as Error).message || "刷新 Token 失败");
    }
  };

  const handleSearch = async () => {
    const q = searchText.trim();
    if (!q) {
      setSearchResults(null);
      return;
    }
    setError(null);
    try {
      const res = await searchCloud(host, q, 100);
      setSearchResults(res.items);
    } catch (err) {
      setError((err as Error).message || "本地缓存搜索失败");
    }
  };

  const handleMkdir = async () => {
    if (!newDirName.trim()) return;
    const fullPath =
      curDir.path === "/" ? `/${newDirName.trim()}` : `${curDir.path}/${newDirName.trim()}`;
    try {
      await createCloudDir(host, fullPath, curDir.cid);
      setNewDirName("");
      setNotice(`已创建目录 ${fullPath}`);
      await loadCloud(curDir.cid, curDir.path, true);
    } catch (err) {
      setError((err as Error).message || "创建目录失败");
    }
  };

  const handleRename = async (item: CloudEntry) => {
    const next = window.prompt("输入新名称：", item.name)?.trim();
    if (!next || next === item.name) return;
    setError(null);
    try {
      await renameCloud(host, item.file_id, next);
      setNotice(`已重命名为 ${next}`);
      await loadCloud(curDir.cid, curDir.path, false);
    } catch (err) {
      setError((err as Error).message || "重命名失败");
    }
  };

  const handleMove = async (item: CloudEntry) => {
    const toCid = window.prompt("输入目标目录 CID（根目录为 0）：", "0")?.trim();
    if (!toCid) return;
    setError(null);
    try {
      await moveCloud(host, [item.file_id], toCid, item.parent_id);
      setNotice(`已移动 ${item.name} -> CID ${toCid}`);
      await loadCloud(curDir.cid, curDir.path, true);
    } catch (err) {
      setError((err as Error).message || "移动失败");
    }
  };

  const handleCopy = async (item: CloudEntry) => {
    const toCid = window.prompt("输入复制目标目录 CID（根目录为 0）：", item.parent_id || "0")?.trim();
    if (!toCid) return;
    setError(null);
    try {
      await copyCloud(host, [item.file_id], toCid);
      setNotice(`已复制 ${item.name} -> CID ${toCid}`);
      if (toCid === curDir.cid) {
        await loadCloud(curDir.cid, curDir.path, true);
      }
    } catch (err) {
      setError((err as Error).message || "复制失败");
    }
  };

  const handleDelete = async (item: CloudEntry) => {
    if (!window.confirm(`确定删除 ${item.name} 吗？`)) return;
    setError(null);
    try {
      await deleteCloud(host, [item.file_id], item.parent_id);
      setNotice(`已删除 ${item.name}`);
      await loadCloud(curDir.cid, curDir.path, true);
    } catch (err) {
      setError((err as Error).message || "删除失败");
    }
  };

  const handleGetPlayUrl = async (item: CloudEntry) => {
    if (!item.pick_code) return;
    setError(null);
    try {
      const data = await fetchPlayUrl(host, item.pick_code);
      setPlayUrlInfo({ name: item.name, data });
      try {
        await navigator.clipboard?.writeText(data.url);
        setNotice(`已生成并复制播放链接：${item.name}`);
      } catch {
        setNotice(`已生成播放链接：${item.name}`);
      }
    } catch (err) {
      setError((err as Error).message || "获取播放链接失败");
    }
  };

  const handleGenerateStrm = async () => {
    if (!strmOutputDir.trim()) {
      setError("请填写 STRM 输出目录");
      return;
    }
    setError(null);
    try {
      const jumpDirs = strmJumpDirs
        .split(/[,\n]/)
        .map((s) => s.trim())
        .filter(Boolean);
      const task = await generateStrm(host, {
        mode: strmMode,
        cloud_cid: curDir.cid,
        cloud_dir: curDir.path,
        output_dir: strmOutputDir.trim(),
        library_id: strmLibraryId.trim() || undefined,
        prune_stale: strmPrune,
        jump_dirs: jumpDirs.length > 0 ? jumpDirs : undefined,
        download_subtitles: strmDownloadSubs,
        skip_existing_strm: strmSkipExisting,
      });
      setNotice(`STRM 生成完成：写入 ${task.written_files}，删除 ${task.deleted_files}`);
      const tasksRes = await fetchStrmTasks(host);
      setStrmTasks(tasksRes.items);
    } catch (err) {
      setError((err as Error).message || "批量生成 STRM 失败");
    }
  };

  const handleListShare = async () => {
    if (!shareUrl.trim()) return;
    setError(null);
    try {
      const res = await listShare(host, shareUrl.trim());
      setShareFiles(res.items);
      setSelectedShareIds(res.items.map((f) => f.file_id));
      setNotice(`解析到 ${res.items.length} 个分享条目`);
    } catch (err) {
      setError((err as Error).message || "解析分享链接失败");
    }
  };

  const handleSaveShare = async () => {
    if (!shareUrl.trim()) return;
    setError(null);
    try {
      const res = await saveShare(host, shareUrl.trim(), shareTargetCid.trim() || "0", selectedShareIds);
      setNotice(`已转存 ${res.saved} 项到 CID ${shareTargetCid.trim() || "0"}`);
    } catch (err) {
      setError((err as Error).message || "转存分享失败");
    }
  };

  const handleSubmitOffline = async () => {
    const urls = offlineText
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter(Boolean);
    if (urls.length === 0) return;
    setError(null);
    try {
      const res = await addOfflineUrls(host, offlineTargetCid.trim() || "0", urls);
      setOfflineResults(res.results);
      setNotice(`已提交 ${res.results.length} 条离线任务`);
    } catch (err) {
      setError((err as Error).message || "提交离线下载失败");
    }
  };

  const displayedItems = searchResults ?? cloudItems;

  return (
    <div className="cm-p115-stack">
      <div className="cm-p115-grid">
        <StatBadge
          label="Cookie 通道"
          value={overview?.capabilities.has_cookie ? "已就绪" : "未配置"}
          tone={overview?.capabilities.has_cookie ? "ok" : "warn"}
        />
        <StatBadge
          label="Open API 通道"
          value={overview?.capabilities.has_open_api ? "已授权" : "未配置"}
          tone={overview?.capabilities.has_open_api ? "ok" : "neutral"}
        />
        <StatBadge label="目录缓存条目" value={String(overview?.stats.catalog_entries ?? 0)} />
        <StatBadge label="待确认宿主动作" value={String(overview?.stats.pending_actions ?? 0)} />
      </div>

      {error ? <div className="cm-p115-error">{error}</div> : null}
      {notice ? <div className="cm-p115-ok">{notice}</div> : null}

      <div className="cm-p115-tabs">
        {(
          [
            ["auth", "账号与授权"],
            ["cloud", "云盘浏览与 STRM 生成"],
            ["share", "分享转存与离线下载"],
            ["uploads", "上传队列与规则"],
            ["events", "每日签到与生活事件"],
          ] as Array<[TabId, string]>
        ).map(([id, label]) => (
          <button
            key={id}
            type="button"
            className="cm-p115-tab"
            data-active={tab === id ? "true" : "false"}
            onClick={() => setTab(id)}
          >
            {label}
          </button>
        ))}
      </div>

      {tab === "auth" ? (
        <div className="cm-p115-two-col">
          <Card
            title="Cookie 通道"
            description="支持所有能力（含分享转存、离线下载、每日积分签到与生活事件同步）"
            actions={
              <StatusPill
                label={overview?.capabilities.has_cookie ? "已连接" : "未配置"}
                tone={overview?.capabilities.has_cookie ? "ok" : "warn"}
              />
            }
          >
            <div className="cm-p115-stack">
              {overview?.config.cookie_preview ? (
                <div className="cm-p115-muted cm-p115-mono">
                  当前 Cookie: {overview.config.cookie_preview}
                </div>
              ) : null}
              <div className="cm-p115-row">
                <select
                  className="cm-p115-select"
                  style={{ width: 220 }}
                  value={qrApp}
                  onChange={(e) => setQrApp(e.target.value)}
                >
                  {qrApps.map((opt) => (
                    <option key={opt.app} value={opt.app}>
                      {opt.label} ({opt.app})
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  className="cm-p115-btn cm-p115-btn-primary"
                  onClick={() => void handleStartCookieQr()}
                >
                  扫码获取
                </button>
              </div>
              {cookieQr ? (
                <div className="cm-p115-qr-box">
                  <img className="cm-p115-qr-img" src={cookieQr.qrcode_url} alt="115 Cookie QR" />
                  <div className="cm-p115-row">
                    <span className="cm-p115-muted">{cookieQrMsg}</span>
                    <button
                      type="button"
                      className="cm-p115-btn"
                      onClick={() => {
                        setCookieQr(null);
                        setCookieQrMsg("");
                      }}
                    >
                      取消
                    </button>
                  </div>
                </div>
              ) : null}
              <label className="cm-p115-field">
                <span>手动粘贴 Cookie</span>
                <textarea
                  className="cm-p115-textarea"
                  rows={2}
                  value={manualCookie}
                  onChange={(e) => setManualCookieInput(e.target.value)}
                  placeholder="UID=...; CID=...; SEID=..."
                />
              </label>
              <ActionBar
                primary={
                  <button type="button" className="cm-p115-btn" onClick={() => void handleSaveManualCookie()}>
                    保存 Cookie
                  </button>
                }
              />
            </div>
          </Card>

          <Card
            title="Open API 通道"
            description="官方 OAuth PKCE 授权；上传与直链解析优先使用 Open API，分享/签到/生活事件仍需 Cookie"
            actions={
              <StatusPill
                label={overview?.capabilities.has_open_api ? "已授权" : "未配置"}
                tone={overview?.capabilities.has_open_api ? "ok" : "neutral"}
              />
            }
          >
            <div className="cm-p115-stack">
              <label className="cm-p115-field">
                <span>Client ID (App ID)</span>
                <div className="cm-p115-row">
                  <input
                    className="cm-p115-input"
                    style={{ flex: 1, minWidth: 160 }}
                    value={openAppIdInput}
                    onChange={(e) => setOpenAppIdInput(e.target.value)}
                    placeholder="请输入 115 开放平台 App ID"
                  />
                  <button
                    type="button"
                    className="cm-p115-btn"
                    onClick={() => void handleSaveOpenAppId()}
                  >
                    保存 App ID
                  </button>
                </div>
              </label>
              {overview?.config.open_token_expires_at ? (
                <div className="cm-p115-muted">
                  Token 过期时间: {formatTs(overview.config.open_token_expires_at)}
                </div>
              ) : null}
              <div className="cm-p115-row">
                <button
                  type="button"
                  className="cm-p115-btn cm-p115-btn-primary"
                  onClick={() => void handleStartOpenQr()}
                >
                  PKCE 扫码授权
                </button>
                <button
                  type="button"
                  className="cm-p115-btn"
                  disabled={!overview?.capabilities.has_open_api}
                  onClick={() => void handleRefreshOpen()}
                >
                  手动刷新 Token
                </button>
              </div>
              {openQr ? (
                <div className="cm-p115-qr-box">
                  {openQr.qrcode_url ? (
                    <img className="cm-p115-qr-img" src={openQr.qrcode_url} alt="115 Open API QR" />
                  ) : (
                    <div className="cm-p115-mono" style={{ wordBreak: "break-all" }}>
                      扫码内容: {openQr.qrcode || openQr.uid}
                    </div>
                  )}
                  <div className="cm-p115-row">
                    <span className="cm-p115-muted">{openQrMsg}</span>
                    <button
                      type="button"
                      className="cm-p115-btn"
                      onClick={() => {
                        setOpenQr(null);
                        setOpenQrMsg("");
                      }}
                    >
                      取消
                    </button>
                  </div>
                </div>
              ) : null}
              <div className="cm-p115-alert">
                提示：{overview?.capabilities.checkin_note ?? "签到与生活事件需要移动端 Cookie 支持。"}
              </div>
            </div>
          </Card>
        </div>
      ) : null}

      {tab === "cloud" ? (
        <div className="cm-p115-stack">
          <Card
            title="云盘目录浏览（默认 DB 缓存优先）"
            description="打开目录先读本地 pan115_catalog.db，未缓存或过期时自动回源 115；点击「刷新（强制回源）」可同步远端删除并更新缓存"
            actions={
              <div className="cm-p115-row">
                {cloudSourceLabel ? (
                  <StatusPill
                    label={
                      cloudSourceLabel === "cache"
                        ? `缓存命中 · ${formatTs(cloudSyncedAt)}`
                        : cloudSourceLabel === "remote"
                          ? `实时网盘 · ${formatTs(cloudSyncedAt)}`
                          : "仅本地 DB"
                    }
                    tone={cloudSourceLabel === "cache" ? "info" : "ok"}
                  />
                ) : null}
                <button
                  type="button"
                  className="cm-p115-btn cm-p115-btn-primary"
                  onClick={() => void loadCloud(curDir.cid, curDir.path, true)}
                >
                  刷新（强制回源）
                </button>
                <button
                  type="button"
                  className="cm-p115-btn"
                  onClick={() => {
                    void invalidateCloudCache(host, { cid: curDir.cid }).then(() =>
                      setNotice(`已失效目录 CID ${curDir.cid} 缓存`),
                    );
                  }}
                >
                  清目录缓存
                </button>
                <button
                  type="button"
                  className="cm-p115-btn"
                  onClick={() => {
                    void clearLinkCache(host).then(() => setNotice("已清空直链缓存"));
                  }}
                >
                  清直链缓存
                </button>
              </div>
            }
          >
            <div className="cm-p115-stack">
              <div className="cm-p115-row">
                {breadcrumbs.map((b, idx) => (
                  <button
                    key={b.cid}
                    type="button"
                    className="cm-p115-btn"
                    onClick={() => setBreadcrumbs((prev) => prev.slice(0, idx + 1))}
                  >
                    {b.name}
                  </button>
                ))}
                <input
                  className="cm-p115-input"
                  style={{ width: 140 }}
                  value={newDirName}
                  onChange={(e) => setNewDirName(e.target.value)}
                  placeholder="新目录名"
                />
                <button type="button" className="cm-p115-btn" onClick={() => void handleMkdir()}>
                  新建目录
                </button>
                <input
                  className="cm-p115-input"
                  style={{ width: 180 }}
                  value={searchText}
                  onChange={(e) => setSearchText(e.target.value)}
                  placeholder="搜索本地缓存..."
                />
                <button type="button" className="cm-p115-btn" onClick={() => void handleSearch()}>
                  搜索
                </button>
                {searchResults ? (
                  <button
                    type="button"
                    className="cm-p115-btn"
                    onClick={() => {
                      setSearchText("");
                      setSearchResults(null);
                    }}
                  >
                    清除搜索
                  </button>
                ) : null}
              </div>
              {playUrlInfo ? (
                <div className="cm-p115-alert cm-p115-stack" style={{ gap: 6 }}>
                  <div className="cm-p115-row" style={{ justifyContent: "space-between" }}>
                    <strong>播放链接：{playUrlInfo.name}</strong>
                    <button
                      type="button"
                      className="cm-p115-btn"
                      onClick={() => setPlayUrlInfo(null)}
                    >
                      关闭
                    </button>
                  </div>
                  <div className="cm-p115-mono" style={{ wordBreak: "break-all" }}>
                    302 直链：{playUrlInfo.data.redirect_url}
                  </div>
                  <div className="cm-p115-mono" style={{ wordBreak: "break-all" }}>
                    流式代理：{playUrlInfo.data.proxy_url}
                  </div>
                </div>
              ) : null}
              <div className="cm-p115-table-wrap">
                <table className="cm-p115-table">
                  <thead>
                    <tr>
                      <th>名称</th>
                      <th>类型</th>
                      <th>大小</th>
                      <th>PickCode</th>
                      <th>操作</th>
                    </tr>
                  </thead>
                  <tbody>
                    {displayedItems.length === 0 ? (
                      <tr>
                        <td colSpan={5} className="cm-p115-muted">
                          {searchResults ? "未找到匹配的缓存条目" : "当前目录为空"}
                        </td>
                      </tr>
                    ) : (
                      displayedItems.map((item) => (
                        <tr key={item.file_id}>
                          <td>
                            {item.is_dir ? (
                              <button
                                type="button"
                                className="cm-p115-btn"
                                onClick={() => {
                                  setSearchResults(null);
                                  setBreadcrumbs((prev) => [
                                    ...prev,
                                    { cid: item.file_id, name: item.name, path: item.path },
                                  ]);
                                }}
                              >
                                📁 {item.name}
                              </button>
                            ) : (
                              <span>{item.name}</span>
                            )}
                            {searchResults ? (
                              <div className="cm-p115-muted cm-p115-mono">{item.path}</div>
                            ) : null}
                          </td>
                          <td>{item.is_dir ? "目录" : "文件"}</td>
                          <td>{item.is_dir ? "—" : formatBytes(item.size)}</td>
                          <td className="cm-p115-mono">{item.pick_code || "—"}</td>
                          <td>
                            <div className="cm-p115-row">
                              {!item.is_dir && item.pick_code ? (
                                <button
                                  type="button"
                                  className="cm-p115-btn"
                                  onClick={() => void handleGetPlayUrl(item)}
                                >
                                  播放链接
                                </button>
                              ) : null}
                              <button
                                type="button"
                                className="cm-p115-btn"
                                onClick={() => void handleRename(item)}
                              >
                                重命名
                              </button>
                              <button
                                type="button"
                                className="cm-p115-btn"
                                onClick={() => void handleMove(item)}
                              >
                                移动
                              </button>
                              <button
                                type="button"
                                className="cm-p115-btn"
                                onClick={() => void handleCopy(item)}
                              >
                                复制
                              </button>
                              <button
                                type="button"
                                className="cm-p115-btn"
                                onClick={() => void handleDelete(item)}
                              >
                                删除
                              </button>
                            </div>
                          </td>
                        </tr>
                      ))
                    )}
                  </tbody>
                </table>
              </div>
            </div>
          </Card>

          <Card title="批量生成 .strm" description={`基于当前目录 ${curDir.path}`}>
            <div className="cm-p115-two-col">
              <label className="cm-p115-field">
                <span>同步模式</span>
                <select
                  className="cm-p115-select"
                  value={strmMode}
                  onChange={(e) => setStrmMode(e.target.value as StrmSyncMode)}
                >
                  <option value="cache">缓存优先（未命中回源 115）</option>
                  <option value="api">强制实时（刷新目录缓存）</option>
                  <option value="db">仅本地 DB 缓存（零 API）</option>
                </select>
              </label>
              <label className="cm-p115-field">
                <span>排除目录（逗号分隔）</span>
                <input
                  className="cm-p115-input"
                  value={strmJumpDirs}
                  onChange={(e) => setStrmJumpDirs(e.target.value)}
                  placeholder="temp, trailers"
                />
              </label>
              <label className="cm-p115-field">
                <span>输出目录（须在宿主授权的可写目录内）</span>
                <input
                  className="cm-p115-input"
                  value={strmOutputDir}
                  onChange={(e) => setStrmOutputDir(e.target.value)}
                  placeholder={overview?.writable_dirs[0] ?? "/data/strm"}
                />
              </label>
              <label className="cm-p115-field">
                <span>通知刷新的媒体库 ID（可选）</span>
                <input
                  className="cm-p115-input"
                  value={strmLibraryId}
                  onChange={(e) => setStrmLibraryId(e.target.value)}
                  placeholder="lib-..."
                />
              </label>
            </div>
            <div className="cm-p115-row" style={{ marginTop: 10 }}>
              <label className="cm-p115-row cm-p115-muted">
                <input
                  type="checkbox"
                  checked={strmSkipExisting}
                  onChange={(e) => setStrmSkipExisting(e.target.checked)}
                />
                跳过已存在文件
              </label>
              <label className="cm-p115-row cm-p115-muted">
                <input
                  type="checkbox"
                  checked={strmDownloadSubs}
                  onChange={(e) => setStrmDownloadSubs(e.target.checked)}
                />
                下载同名字幕
              </label>
              <label className="cm-p115-row cm-p115-muted">
                <input
                  type="checkbox"
                  checked={strmPrune}
                  onChange={(e) => setStrmPrune(e.target.checked)}
                />
                清理过期 .strm（受删除保护阈值限制）
              </label>
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn-primary"
                onClick={() => void handleGenerateStrm()}
              >
                开始生成 .strm
              </button>
            </div>
            {strmTasks.length > 0 ? (
              <div className="cm-p115-table-wrap" style={{ marginTop: 12 }}>
                <table className="cm-p115-table">
                  <thead>
                    <tr>
                      <th>时间</th>
                      <th>模式</th>
                      <th>云盘目录</th>
                      <th>状态</th>
                      <th>写入/删除</th>
                    </tr>
                  </thead>
                  <tbody>
                    {strmTasks.map((t) => (
                      <tr key={t.id}>
                        <td>{formatTs(t.created_at)}</td>
                        <td>{t.mode}</td>
                        <td className="cm-p115-mono">{t.cloud_dir}</td>
                        <td>{t.status}</td>
                        <td>
                          {t.written_files} / {t.deleted_files}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : null}
          </Card>
        </div>
      ) : null}

      {tab === "share" ? (
        <div className="cm-p115-two-col">
          <Card title="115 分享解析与转存" description="支持 115.com / anxia.com / 115cdn.com 分享链接">
            {!overview?.capabilities.can_share ? (
              <div className="cm-p115-alert">仅 Cookie 通道支持分享解析与转存，请先配置 Cookie。</div>
            ) : null}
            <div className="cm-p115-stack" style={{ marginTop: 10 }}>
              <label className="cm-p115-field">
                <span>分享链接</span>
                <input
                  className="cm-p115-input"
                  value={shareUrl}
                  onChange={(e) => setShareUrl(e.target.value)}
                  placeholder="https://115.com/s/xxxx?password=yyyy"
                />
              </label>
              <div className="cm-p115-row">
                <button
                  type="button"
                  className="cm-p115-btn cm-p115-btn-primary"
                  disabled={!overview?.capabilities.can_share}
                  onClick={() => void handleListShare()}
                >
                  解析分享
                </button>
                <input
                  className="cm-p115-input"
                  style={{ width: 150 }}
                  value={shareTargetCid}
                  onChange={(e) => setShareTargetCid(e.target.value)}
                  placeholder="目标 CID（默认 0）"
                />
                <button
                  type="button"
                  className="cm-p115-btn"
                  disabled={!overview?.capabilities.can_share || shareFiles.length === 0}
                  onClick={() => void handleSaveShare()}
                >
                  转存所选 ({selectedShareIds.length})
                </button>
              </div>
              {shareFiles.length > 0 ? (
                <div className="cm-p115-table-wrap">
                  <table className="cm-p115-table">
                    <thead>
                      <tr>
                        <th>选择</th>
                        <th>名称</th>
                        <th>大小</th>
                      </tr>
                    </thead>
                    <tbody>
                      {shareFiles.map((f) => (
                        <tr key={f.file_id}>
                          <td>
                            <input
                              type="checkbox"
                              checked={selectedShareIds.includes(f.file_id)}
                              onChange={(e) =>
                                setSelectedShareIds((prev) =>
                                  e.target.checked
                                    ? [...prev, f.file_id]
                                    : prev.filter((id) => id !== f.file_id),
                                )
                              }
                            />
                          </td>
                          <td>{f.is_dir ? `📁 ${f.file_name}` : f.file_name}</td>
                          <td>{f.is_dir ? "—" : formatBytes(f.file_size)}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              ) : null}
            </div>
          </Card>

          <Card title="离线下载" description="支持 magnet / ed2k / HTTP 链接（每行一条）">
            {!overview?.capabilities.can_offline ? (
              <div className="cm-p115-alert">仅 Cookie 通道支持离线下载，请先配置 Cookie。</div>
            ) : null}
            <div className="cm-p115-stack" style={{ marginTop: 10 }}>
              <label className="cm-p115-field">
                <span>目标目录 CID（默认 0 根目录）</span>
                <input
                  className="cm-p115-input"
                  value={offlineTargetCid}
                  onChange={(e) => setOfflineTargetCid(e.target.value)}
                  placeholder="0"
                />
              </label>
              <label className="cm-p115-field">
                <span>下载链接列表</span>
                <textarea
                  className="cm-p115-textarea"
                  rows={5}
                  value={offlineText}
                  onChange={(e) => setOfflineText(e.target.value)}
                  placeholder={"magnet:?xt=urn:btih:...\ned2k://..."}
                />
              </label>
              <ActionBar
                primary={
                  <button
                    type="button"
                    className="cm-p115-btn cm-p115-btn-primary"
                    disabled={!overview?.capabilities.can_offline}
                    onClick={() => void handleSubmitOffline()}
                  >
                    提交离线下载
                  </button>
                }
              />
              {offlineResults.length > 0 ? (
                <div className="cm-p115-table-wrap">
                  <table className="cm-p115-table">
                    <thead>
                      <tr>
                        <th>状态</th>
                        <th>结果</th>
                        <th>链接</th>
                      </tr>
                    </thead>
                    <tbody>
                      {offlineResults.map((r, i) => (
                        <tr key={i}>
                          <td>
                            <StatusPill label={r.ok ? "成功" : "失败"} tone={r.ok ? "ok" : "danger"} />
                          </td>
                          <td>{r.message}</td>
                          <td className="cm-p115-mono">{r.url}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              ) : null}
            </div>
          </Card>
        </div>
      ) : null}

      {tab === "uploads" ? (
        <Card
          title="上传任务队列"
          description="transfer.completed 触发上传后，自动向宿主提交原地 replace_with_strm 动作"
          actions={
            <button type="button" className="cm-p115-btn" onClick={() => void loadTabData("uploads")}>
              刷新队列
            </button>
          }
        >
          <div className="cm-p115-table-wrap">
            <table className="cm-p115-table">
              <thead>
                <tr>
                  <th>文件</th>
                  <th>目标目录</th>
                  <th>大小</th>
                  <th>进度</th>
                  <th>状态</th>
                  <th>秒传</th>
                </tr>
              </thead>
              <tbody>
                {uploads.length === 0 ? (
                  <tr>
                    <td colSpan={6} className="cm-p115-muted">
                      暂无上传任务；请在「设置」中为媒体库配置自动上传规则。
                    </td>
                  </tr>
                ) : (
                  uploads.map((j) => (
                    <tr key={j.id}>
                      <td className="cm-p115-mono">{j.relative_path}</td>
                      <td className="cm-p115-mono">{j.target_dir}</td>
                      <td>{formatBytes(j.size_bytes)}</td>
                      <td>{j.progress_pct.toFixed(0)}%</td>
                      <td>
                        <StatusPill
                          label={j.status}
                          tone={
                            j.status === "completed"
                              ? "ok"
                              : j.status === "failed"
                                ? "danger"
                                : "neutral"
                          }
                        />
                      </td>
                      <td>{j.rapid_hit ? "是" : "否"}</td>
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>
        </Card>
      ) : null}

      {tab === "events" ? (
        <div className="cm-p115-two-col">
          <Card
            title="每日积分签到"
            description={checkinNote}
            actions={
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn-primary"
                disabled={!checkinSupported}
                onClick={() => {
                  void runCheckinNow(host)
                    .then((res) => {
                      setNotice(res.message);
                      return loadTabData("events");
                    })
                    .catch((err) => setError((err as Error).message));
                }}
              >
                立即签到
              </button>
            }
          >
            {!checkinSupported ? (
              <div className="cm-p115-alert">
                仅 Cookie 通道支持每日积分签到（需移动端/Android/TV Cookie）。当前已自动降级禁用。
              </div>
            ) : null}
            <div className="cm-p115-table-wrap" style={{ marginTop: 10 }}>
              <table className="cm-p115-table">
                <thead>
                  <tr>
                    <th>日期</th>
                    <th>状态</th>
                    <th>说明</th>
                  </tr>
                </thead>
                <tbody>
                  {checkinHistory.length === 0 ? (
                    <tr>
                      <td colSpan={3} className="cm-p115-muted">
                        暂无签到记录
                      </td>
                    </tr>
                  ) : (
                    checkinHistory.map((h) => (
                      <tr key={h.id}>
                        <td>{h.day_key}</td>
                        <td>{h.status}</td>
                        <td>{h.message}</td>
                      </tr>
                    ))
                  )}
                </tbody>
              </table>
            </div>
          </Card>

          <Card
            title="生活事件同步"
            description={`${lifeNote} · 游标 #${lifeCursor} · 上次轮询 ${formatTs(lifeLastPoll)}`}
            actions={
              <div className="cm-p115-row">
                <button
                  type="button"
                  className="cm-p115-btn"
                  disabled={!lifeSupported}
                  onClick={() => {
                    void enableLifeEvents(host)
                      .then(() => {
                        setNotice("已向 115 开启生活事件");
                        return loadTabData("events");
                      })
                      .catch((err) => setError((err as Error).message));
                  }}
                >
                  开启事件
                </button>
                <button
                  type="button"
                  className="cm-p115-btn cm-p115-btn-primary"
                  disabled={!lifeSupported}
                  onClick={() => {
                    void pollLifeEvents(host)
                      .then((res) => {
                        setNotice(`拉取 ${res.fetched} 条，新增 ${res.inserted} 条`);
                        return loadTabData("events");
                      })
                      .catch((err) => setError((err as Error).message));
                  }}
                >
                  立即轮询
                </button>
              </div>
            }
          >
            {!lifeSupported ? (
              <div className="cm-p115-alert">
                仅 Cookie 通道支持生活事件增量同步。当前已自动降级禁用。
              </div>
            ) : null}
            <div className="cm-p115-table-wrap" style={{ marginTop: 10 }}>
              <table className="cm-p115-table">
                <thead>
                  <tr>
                    <th>ID</th>
                    <th>类型</th>
                    <th>文件名</th>
                    <th>时间</th>
                  </tr>
                </thead>
                <tbody>
                  {lifeItems.length === 0 ? (
                    <tr>
                      <td colSpan={4} className="cm-p115-muted">
                        暂无生活事件记录
                      </td>
                    </tr>
                  ) : (
                    lifeItems.slice(0, 30).map((item) => (
                      <tr key={item.event_id}>
                        <td className="cm-p115-mono">{item.event_id}</td>
                        <td>{lifeEventLabel(item.event_type)}</td>
                        <td className="cm-p115-mono">{item.file_name}</td>
                        <td>{formatTs(item.update_time)}</td>
                      </tr>
                    ))
                  )}
                </tbody>
              </table>
            </div>
          </Card>
        </div>
      ) : null}
    </div>
  );
}
