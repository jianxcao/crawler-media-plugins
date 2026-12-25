import "./style.css";

import { useCallback, useEffect, useState } from "react";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatBadge, StatusPill } from "@crawler-media/plugin-ui-kit";

import {
  type CheckInRecord,
  type CloudEntry,
  type CookieQrSession,
  type LifeEventItem,
  type OpenQrSession,
  type OverviewResponse,
  type QrAppOption,
  type StrmTaskRecord,
  type UploadJobRecord,
  clearLinkCache,
  createCloudDir,
  enableLifeEvents,
  exchangeCookieQr,
  exchangeOpenQr,
  fetchCheckinStatus,
  fetchCookieQrApps,
  fetchLifeEventsList,
  fetchLifeEventsStatus,
  fetchOverview,
  fetchStrmTasks,
  fetchUploads,
  formatBytes,
  formatTs,
  generateStrm,
  lifeEventLabel,
  listCloud,
  pollCookieQr,
  pollLifeEvents,
  pollOpenQr,
  refreshOpenToken,
  runCheckinNow,
  setManualCookie,
  startCookieQr,
  startOpenQr,
} from "./api";

type TabId = "auth" | "cloud" | "uploads" | "events";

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
  const [openQr, setOpenQr] = useState<OpenQrSession | null>(null);
  const [openQrMsg, setOpenQrMsg] = useState("");

  // Cloud & STRM state
  const [breadcrumbs, setBreadcrumbs] = useState<Array<{ cid: string; name: string; path: string }>>([
    { cid: "0", name: "根目录", path: "/" },
  ]);
  const [cloudSource, setCloudSource] = useState<"api" | "db">("api");
  const [cloudItems, setCloudItems] = useState<CloudEntry[]>([]);
  const [newDirName, setNewDirName] = useState("");
  const [strmOutputDir, setStrmOutputDir] = useState("");
  const [strmLibraryId, setStrmLibraryId] = useState("");
  const [strmPrune, setStrmPrune] = useState(false);
  const [strmTasks, setStrmTasks] = useState<StrmTaskRecord[]>([]);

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
    async (cid: string, dirPath: string, source: "api" | "db") => {
      setError(null);
      try {
        const res = await listCloud(host, cid, dirPath, source);
        setCloudItems(res.items);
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
            loadCloud(curDir.cid, curDir.path, cloudSource),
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
    [cloudSource, curDir.cid, curDir.path, host, loadCloud],
  );

  useEffect(() => {
    void loadOverview();
  }, [loadOverview]);

  useEffect(() => {
    void loadTabData(tab);
  }, [tab, loadTabData]);

  // Cookie QR actions
  const handleStartCookieQr = async () => {
    setError(null);
    setCookieQrMsg("正在获取二维码...");
    try {
      const session = await startCookieQr(host, qrApp);
      setCookieQr(session);
      setCookieQrMsg("请使用 115 App 扫码确认");
    } catch (err) {
      setError((err as Error).message || "启动扫码失败");
    }
  };

  const handleCheckCookieQr = async () => {
    if (!cookieQr) return;
    try {
      const st = await pollCookieQr(host, cookieQr.uid, cookieQr.time, cookieQr.sign);
      if (st.status === 2) {
        await exchangeCookieQr(host, cookieQr.uid, cookieQr.app);
        setCookieQr(null);
        setCookieQrMsg("");
        setNotice("Cookie 扫码授权成功");
        await loadOverview();
      } else {
        setCookieQrMsg(st.msg || `状态码: ${st.status}`);
      }
    } catch (err) {
      setError((err as Error).message || "检查扫码状态失败");
    }
  };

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

  // Open API QR actions
  const handleStartOpenQr = async () => {
    setError(null);
    setOpenQrMsg("正在发起 PKCE 扫码...");
    try {
      const session = await startOpenQr(host);
      setOpenQr(session);
      setOpenQrMsg("请扫码授权 Open API");
    } catch (err) {
      setError((err as Error).message || "发起 Open API 扫码失败");
    }
  };

  const handleCheckOpenQr = async () => {
    if (!openQr) return;
    try {
      const st = await pollOpenQr(host, openQr.uid, openQr.time, openQr.sign);
      if (st.status === 2) {
        await exchangeOpenQr(host, openQr.uid);
        setOpenQr(null);
        setOpenQrMsg("");
        setNotice("Open API 授权成功");
        await loadOverview();
      } else {
        setOpenQrMsg(st.msg || `状态码: ${st.status}`);
      }
    } catch (err) {
      setError((err as Error).message || "查询 Open API 扫码失败");
    }
  };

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

  const handleMkdir = async () => {
    if (!newDirName.trim()) return;
    const fullPath =
      curDir.path === "/" ? `/${newDirName.trim()}` : `${curDir.path}/${newDirName.trim()}`;
    try {
      await createCloudDir(host, fullPath);
      setNewDirName("");
      setNotice(`已创建目录 ${fullPath}`);
      await loadCloud(curDir.cid, curDir.path, "api");
    } catch (err) {
      setError((err as Error).message || "创建目录失败");
    }
  };

  const handleGenerateStrm = async () => {
    if (!strmOutputDir.trim()) {
      setError("请填写 STRM 输出目录");
      return;
    }
    setError(null);
    try {
      const task = await generateStrm(host, {
        mode: cloudSource,
        cloud_cid: curDir.cid,
        cloud_dir: curDir.path,
        output_dir: strmOutputDir.trim(),
        library_id: strmLibraryId.trim() || undefined,
        prune_stale: strmPrune,
      });
      setNotice(`STRM 生成完成：写入 ${task.written_files}，删除 ${task.deleted_files}`);
      const tasksRes = await fetchStrmTasks(host);
      setStrmTasks(tasksRes.items);
    } catch (err) {
      setError((err as Error).message || "批量生成 STRM 失败");
    }
  };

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
            description="支持所有能力（含每日积分签到与生活事件同步）"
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
                <button type="button" className="cm-p115-btn cm-p115-btn-primary" onClick={() => void handleStartCookieQr()}>
                  扫码获取
                </button>
              </div>
              {cookieQr ? (
                <div className="cm-p115-qr-box">
                  <img className="cm-p115-qr-img" src={cookieQr.qrcode_url} alt="115 Cookie QR" />
                  <div className="cm-p115-row">
                    <button type="button" className="cm-p115-btn" onClick={() => void handleCheckCookieQr()}>
                      我已扫码确认
                    </button>
                    <span className="cm-p115-muted">{cookieQrMsg}</span>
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
            description="官方 OAuth PKCE 授权；上传与直链解析优先使用 Open API，签到与生活事件仍需 Cookie"
            actions={
              <StatusPill
                label={overview?.capabilities.has_open_api ? "已授权" : "未配置"}
                tone={overview?.capabilities.has_open_api ? "ok" : "neutral"}
              />
            }
          >
            <div className="cm-p115-stack">
              <div className="cm-p115-muted">
                App ID: {overview?.config.open_app_id ?? "100197296"}
                {overview?.config.open_token_expires_at
                  ? ` · 过期时间: ${formatTs(overview.config.open_token_expires_at)}`
                  : ""}
              </div>
              <div className="cm-p115-row">
                <button type="button" className="cm-p115-btn cm-p115-btn-primary" onClick={() => void handleStartOpenQr()}>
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
                  <div className="cm-p115-mono" style={{ wordBreak: "break-all" }}>
                    扫码内容: {openQr.qrcode || openQr.uid}
                  </div>
                  <div className="cm-p115-row">
                    <button type="button" className="cm-p115-btn" onClick={() => void handleCheckOpenQr()}>
                      确认授权并换取 Token
                    </button>
                    <span className="cm-p115-muted">{openQrMsg}</span>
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
            title="云盘目录浏览"
            description="支持实时 API 浏览（同步写入 pan115_catalog.db）或直接读取本地缓存"
            actions={
              <div className="cm-p115-row">
                <select
                  className="cm-p115-select"
                  style={{ width: 130 }}
                  value={cloudSource}
                  onChange={(e) => setCloudSource(e.target.value as "api" | "db")}
                >
                  <option value="api">实时 API</option>
                  <option value="db">本地 DB 缓存</option>
                </select>
                <button
                  type="button"
                  className="cm-p115-btn"
                  onClick={() => void loadCloud(curDir.cid, curDir.path, cloudSource)}
                >
                  刷新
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
                  style={{ width: 160 }}
                  value={newDirName}
                  onChange={(e) => setNewDirName(e.target.value)}
                  placeholder="新目录名"
                />
                <button type="button" className="cm-p115-btn" onClick={() => void handleMkdir()}>
                  新建目录
                </button>
              </div>
              <div className="cm-p115-table-wrap">
                <table className="cm-p115-table">
                  <thead>
                    <tr>
                      <th>名称</th>
                      <th>类型</th>
                      <th>大小</th>
                      <th>PickCode</th>
                    </tr>
                  </thead>
                  <tbody>
                    {cloudItems.length === 0 ? (
                      <tr>
                        <td colSpan={4} className="cm-p115-muted">
                          当前目录为空
                        </td>
                      </tr>
                    ) : (
                      cloudItems.map((item) => (
                        <tr key={item.file_id}>
                          <td>
                            {item.is_dir ? (
                              <button
                                type="button"
                                className="cm-p115-btn"
                                onClick={() =>
                                  setBreadcrumbs((prev) => [
                                    ...prev,
                                    { cid: item.file_id, name: item.name, path: item.path },
                                  ])
                                }
                              >
                                📁 {item.name}
                              </button>
                            ) : (
                              item.name
                            )}
                          </td>
                          <td>{item.is_dir ? "目录" : "文件"}</td>
                          <td>{item.is_dir ? "—" : formatBytes(item.size)}</td>
                          <td className="cm-p115-mono">{item.pick_code || "—"}</td>
                        </tr>
                      ))
                    )}
                  </tbody>
                </table>
              </div>
            </div>
          </Card>

          <Card title="批量生成 .strm" description={`基于当前目录 ${curDir.path}（模式：${cloudSource}）`}>
            <div className="cm-p115-two-col">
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
