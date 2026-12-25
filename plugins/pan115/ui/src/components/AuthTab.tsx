import { useEffect, useRef, useState } from "react";
import type { PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

import {
  type CapabilitySummary,
  type CookieQrSession,
  type OpenQrSession,
  type OverviewResponse,
  type QrAppOption,
  copyToClipboard,
  exchangeCookieQr,
  exchangeOpenQr,
  fetchCookieQrApps,
  fetchRawCookie,
  formatTs,
  pollCookieQr,
  pollOpenQr,
  refreshOpenToken,
  setManualCookie as saveManualCookieApi,
  startCookieQr,
  startOpenQr,
  updateConfig,
} from "../api";
import { CheckIcon, CopyIcon, EditIcon, EyeIcon, EyeOffIcon, KeyIcon, RefreshIcon } from "../icons";
import { Tooltip } from "./Tooltip";

interface AuthTabProps {
  host: PluginHostSDK;
  overview: OverviewResponse | null;
  onChanged: () => Promise<void>;
  onError: (msg: string | null) => void;
  onMessage: (msg: string | null) => void;
}

export function AuthTab({ host, overview, onChanged, onError, onMessage }: AuthTabProps) {
  const [qrApps, setQrApps] = useState<QrAppOption[]>([]);
  const [qrApp, setQrApp] = useState("android");
  const [cookieMode, setCookieMode] = useState<"qr" | "manual">("qr");
  const [cookieQr, setCookieQr] = useState<CookieQrSession | null>(null);
  const [cookieQrStatus, setCookieQrStatus] = useState("");
  const [manualCookie, setManualCookie] = useState("");
  const [revealedCookie, setRevealedCookie] = useState<string | null>(null);

  const [editingOpenAppId, setEditingOpenAppId] = useState(false);
  const [openAppIdInput, setOpenAppIdInput] = useState("");
  const [openQr, setOpenQr] = useState<OpenQrSession | null>(null);
  const [openQrStatus, setOpenQrStatus] = useState("");
  const [busy, setBusy] = useState<string | null>(null);

  const cookiePollingRef = useRef<number | null>(null);
  const openPollingRef = useRef<number | null>(null);

  useEffect(() => {
    fetchCookieQrApps(host)
      .then((res) => {
        setQrApps(res.apps);
        if (res.apps.length > 0 && !res.apps.some((a) => a.app === qrApp)) {
          setQrApp(res.apps[0].app);
        }
      })
      .catch(() => {});
  }, [host]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (overview) {
      setOpenAppIdInput((prev) => prev || overview.config.open_app_id || "");
      if (overview.config.qr_app) setQrApp(overview.config.qr_app);
    }
  }, [overview]);

  const stopCookiePoll = () => {
    if (cookiePollingRef.current !== null) {
      window.clearInterval(cookiePollingRef.current);
      cookiePollingRef.current = null;
    }
  };

  const stopOpenPoll = () => {
    if (openPollingRef.current !== null) {
      window.clearInterval(openPollingRef.current);
      openPollingRef.current = null;
    }
  };

  useEffect(() => {
    return () => {
      stopCookiePoll();
      stopOpenPoll();
    };
  }, []);

  const handleCapabilitiesHint = (caps: CapabilitySummary, prefix: string) => {
    if (caps.can_checkin && caps.can_life_events) {
      onMessage(`${prefix}（签到与生活事件均已就绪）`);
    } else {
      onMessage(prefix);
    }
  };

  const handleCopyCookie = async () => {
    setBusy("cookie-copy");
    onError(null);
    try {
      const value = revealedCookie ?? (await fetchRawCookie(host)).cookie;
      if (!value) {
        onError("当前未保存 Cookie");
        return;
      }
      const ok = await copyToClipboard(value);
      onMessage(ok ? "已复制完整 Cookie" : "复制失败，请点击「显示完整」后手动复制");
    } catch (err) {
      onError((err as Error).message || "读取 Cookie 失败");
    } finally {
      setBusy(null);
    }
  };

  const handleToggleRevealCookie = async () => {
    if (revealedCookie !== null) {
      setRevealedCookie(null);
      return;
    }
    setBusy("cookie-reveal");
    onError(null);
    try {
      const res = await fetchRawCookie(host);
      setRevealedCookie(res.cookie || "");
    } catch (err) {
      onError((err as Error).message || "读取 Cookie 失败");
    } finally {
      setBusy(null);
    }
  };

  const startCookieQrFlow = async () => {
    stopCookiePoll();
    setBusy("cookie-qr");
    onError(null);
    onMessage(null);
    try {
      const session = await startCookieQr(host, qrApp);
      setCookieQr(session);
      setCookieQrStatus("等待 115 App 扫码...");

      cookiePollingRef.current = window.setInterval(async () => {
        try {
          const st = await pollCookieQr(host, session.uid, session.time, session.sign);
          if (st.status === 0) {
            setCookieQrStatus(st.msg || "等待扫码...");
          } else if (st.status === 1) {
            setCookieQrStatus("已扫码，请在手机上点击确认登录...");
          } else if (st.status === 2) {
            stopCookiePoll();
            setCookieQrStatus("正在换取 Cookie...");
            const done = await exchangeCookieQr(host, session.uid, session.app);
            setCookieQr(null);
            setCookieQrStatus("");
            setRevealedCookie(null);
            handleCapabilitiesHint(done.capabilities, "Cookie 通道登录成功");
            await onChanged();
          } else {
            stopCookiePoll();
            setCookieQrStatus(st.msg || "二维码已失效，请重新生成");
          }
        } catch (err) {
          stopCookiePoll();
          setCookieQrStatus("");
          onError((err as Error).message || "轮询扫码状态失败");
        }
      }, 1200);
    } catch (err) {
      onError((err as Error).message || "生成 Cookie 二维码失败");
    } finally {
      setBusy(null);
    }
  };

  const saveManualCookie = async () => {
    if (!manualCookie.trim()) return;
    setBusy("cookie-save");
    onError(null);
    onMessage(null);
    try {
      const res = await saveManualCookieApi(host, manualCookie.trim());
      setManualCookie("");
      setRevealedCookie(null);
      handleCapabilitiesHint(res.capabilities, "已覆盖保存新 Cookie");
      await onChanged();
    } catch (err) {
      onError((err as Error).message || "保存 Cookie 失败");
    } finally {
      setBusy(null);
    }
  };

  const saveOpenAppIdOnly = async () => {
    const trimmed = openAppIdInput.trim();
    if (!trimmed) {
      onError("请填写 115 开放平台 Client ID (App ID)");
      return;
    }
    setBusy("open-appid");
    onError(null);
    onMessage(null);
    try {
      await updateConfig(host, { open_app_id: trimmed });
      onMessage("Client ID 已保存；如需使用新 App ID，请继续扫码授权");
      await onChanged();
    } catch (err) {
      onError((err as Error).message || "保存 Client ID 失败");
    } finally {
      setBusy(null);
    }
  };

  const startOpenQrFlow = async () => {
    stopOpenPoll();
    const appId = openAppIdInput.trim();
    if (!appId) {
      onError("请先填写 115 开放平台 Client ID (App ID)");
      return;
    }
    setBusy("open-qr");
    onError(null);
    onMessage(null);
    try {
      const session = await startOpenQr(host, appId);
      setOpenQr(session);
      setOpenQrStatus("等待 115 App 扫码授权 Open API...");

      openPollingRef.current = window.setInterval(async () => {
        try {
          const st = await pollOpenQr(host, session.uid, session.time, session.sign);
          if (st.status === 0) {
            setOpenQrStatus(st.msg || "等待扫码...");
          } else if (st.status === 1) {
            setOpenQrStatus("已扫码，请在手机上确认授权...");
          } else if (st.status === 2) {
            stopOpenPoll();
            setOpenQrStatus("正在换取 Open API Token...");
            const done = await exchangeOpenQr(host, session.uid);
            setOpenQr(null);
            setOpenQrStatus("");
            setEditingOpenAppId(false);
            handleCapabilitiesHint(done.capabilities, "Open API 授权成功");
            await onChanged();
          } else {
            stopOpenPoll();
            setOpenQrStatus(st.msg || "授权二维码已失效，请重试");
          }
        } catch (err) {
          stopOpenPoll();
          setOpenQrStatus("");
          onError((err as Error).message || "轮询 Open API 授权状态失败");
        }
      }, 1200);
    } catch (err) {
      onError((err as Error).message || "启动 Open API 授权失败");
    } finally {
      setBusy(null);
    }
  };

  const handleRefreshOpen = async () => {
    setBusy("open-refresh");
    onError(null);
    onMessage(null);
    try {
      await refreshOpenToken(host);
      onMessage("Open API Token 已刷新");
      await onChanged();
    } catch (err) {
      onError((err as Error).message || "刷新 Token 失败");
    } finally {
      setBusy(null);
    }
  };

  const hasCookie = Boolean(overview?.capabilities.has_cookie);
  const hasOpen = Boolean(overview?.capabilities.has_open_api);
  const showOpenEditForm = !hasOpen || editingOpenAppId || openQr !== null;

  return (
    <div className="cm-p115-two-col">
      <section className="cm-p115-panel">
        <div className="cm-p115-panel__head">
          <div>
            <h3 className="cm-p115-panel__title">
              <KeyIcon />
              Cookie 通道
            </h3>
            <p className="cm-p115-panel__desc">
              覆盖全部能力：分享转存、离线下载、每日积分签到与生活事件轮询均依赖 Cookie。
            </p>
          </div>
          <span className="cm-p115-pill" data-tone={hasCookie ? "ok" : "warn"}>
            <span className="cm-p115-dot" data-tone={hasCookie ? "ok" : "warn"} />
            {hasCookie ? "已连接" : "未配置"}
          </span>
        </div>

        {hasCookie ? (
          <div className="cm-p115-cred-box">
            <div className="cm-p115-between">
              <div className="cm-p115-row">
                <span className="cm-p115-faint">当前生效凭证</span>
                {overview?.config.qr_app ? (
                  <span className="cm-p115-pill">{overview.config.qr_app}</span>
                ) : null}
              </div>
              <div className="cm-p115-row">
                <Tooltip content={revealedCookie !== null ? "隐藏完整 Cookie" : "显示完整 Cookie"}>
                  <button
                    type="button"
                    className="cm-p115-icon-btn"
                    aria-label={revealedCookie !== null ? "隐藏 Cookie" : "显示完整 Cookie"}
                    disabled={busy !== null}
                    onClick={() => void handleToggleRevealCookie()}
                  >
                    {revealedCookie !== null ? (
                      <EyeOffIcon width={15} height={15} />
                    ) : (
                      <EyeIcon width={15} height={15} />
                    )}
                  </button>
                </Tooltip>
                <Tooltip content="复制完整 Cookie 到剪贴板">
                  <button
                    type="button"
                    className="cm-p115-btn cm-p115-btn--sm"
                    disabled={busy !== null}
                    onClick={() => void handleCopyCookie()}
                  >
                    <CopyIcon width={13} height={13} />
                    复制 Cookie
                  </button>
                </Tooltip>
              </div>
            </div>
            <div className="cm-p115-cred-val">
              {revealedCookie !== null ? revealedCookie : overview?.config.cookie_preview || "已保存"}
            </div>
          </div>
        ) : null}

        <div className="cm-p115-between">
          <span className="cm-p115-field__label">{hasCookie ? "更新或替换凭证" : "配置 Cookie"}</span>
          <div className="cm-p115-seg">
            <button
              type="button"
              className="cm-p115-seg__item"
              data-active={cookieMode === "qr" ? "true" : "false"}
              onClick={() => setCookieMode("qr")}
            >
              扫码获取
            </button>
            <button
              type="button"
              className="cm-p115-seg__item"
              data-active={cookieMode === "manual" ? "true" : "false"}
              onClick={() => setCookieMode("manual")}
            >
              手动粘贴
            </button>
          </div>
        </div>

        {cookieMode === "qr" ? (
          <div className="cm-p115-stack-sm">
            <div className="cm-p115-row">
              <select
                className="cm-p115-select"
                style={{ flex: 1, minWidth: 180 }}
                value={qrApp}
                onChange={(e) => setQrApp(e.target.value)}
                aria-label="选择 115 扫码客户端类型"
              >
                {(qrApps.length > 0
                  ? qrApps
                  : [
                      { app: "android", label: "115生活 (Android)" },
                      { app: "tv", label: "115网盘 (TV)" },
                      { app: "web", label: "网页端 (Web)" },
                    ]
                ).map((opt) => (
                  <option key={opt.app} value={opt.app}>
                    {opt.label} ({opt.app})
                  </option>
                ))}
              </select>
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--primary"
                disabled={busy !== null}
                onClick={() => void startCookieQrFlow()}
              >
                {busy === "cookie-qr"
                  ? "生成中..."
                  : hasCookie
                    ? "重新扫码登录"
                    : "扫码登录"}
              </button>
            </div>
            <span className="cm-p115-field__hint">
              建议优先使用 Android / TV 端扫码，可同时解锁积分签到与生活事件。
            </span>

            {cookieQr ? (
              <div className="cm-p115-qr-box">
                {cookieQr.qrcode_url ? (
                  <img
                    className="cm-p115-qr-img"
                    src={cookieQr.qrcode_url}
                    alt="115 Cookie 登录二维码"
                  />
                ) : null}
                <span className="cm-p115-muted">
                  {cookieQrStatus || "请使用 115 App 扫描二维码"}
                </span>
                <button
                  type="button"
                  className="cm-p115-btn cm-p115-btn--sm"
                  onClick={() => {
                    stopCookiePoll();
                    setCookieQr(null);
                    setCookieQrStatus("");
                  }}
                >
                  取消扫码
                </button>
              </div>
            ) : null}
          </div>
        ) : (
          <div className="cm-p115-stack-sm">
            <label className="cm-p115-field">
              <span className="cm-p115-field__label">
                {hasCookie ? "粘贴新 Cookie（保存将覆盖当前凭证）" : "粘贴 Cookie"}
              </span>
              <textarea
                className="cm-p115-textarea cm-p115-mono"
                rows={3}
                value={manualCookie}
                onChange={(e) => setManualCookie(e.target.value)}
                placeholder="UID=...; CID=...; SEID=..."
              />
            </label>
            <div className="cm-p115-between">
              <span className="cm-p115-faint">支持直接从浏览器或 pan-302 复制后粘贴。</span>
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--primary"
                disabled={busy !== null || !manualCookie.trim()}
                onClick={() => void saveManualCookie()}
              >
                <CheckIcon width={14} height={14} />
                {hasCookie ? "保存并覆盖" : "保存 Cookie"}
              </button>
            </div>
          </div>
        )}
      </section>

      <section className="cm-p115-panel">
        <div className="cm-p115-panel__head">
          <div>
            <h3 className="cm-p115-panel__title">
              <KeyIcon />
              Open API 通道
            </h3>
            <p className="cm-p115-panel__desc">
              官方 OAuth PKCE 通道；直链解析、上传与目录读写优先使用 Open API，稳定且限流友好。
            </p>
          </div>
          <span className="cm-p115-pill" data-tone={hasOpen ? "ok" : "neutral"}>
            <span className="cm-p115-dot" data-tone={hasOpen ? "ok" : undefined} />
            {hasOpen ? "已授权" : "未配置"}
          </span>
        </div>

        {hasOpen && !showOpenEditForm ? (
          <div className="cm-p115-stack-sm">
            <div className="cm-p115-cred-box">
              <div className="cm-p115-between">
                <span className="cm-p115-faint">当前 Client ID (App ID)</span>
                <Tooltip content="复制 App ID">
                  <button
                    type="button"
                    className="cm-p115-icon-btn"
                    aria-label="复制 App ID"
                    onClick={async () => {
                      const ok = await copyToClipboard(overview?.config.open_app_id ?? "");
                      onMessage(ok ? "已复制 App ID" : "复制失败");
                    }}
                  >
                    <CopyIcon width={14} height={14} />
                  </button>
                </Tooltip>
              </div>
              <div className="cm-p115-cred-val">{overview?.config.open_app_id || "—"}</div>
              <div className="cm-p115-faint cm-p115-mono">
                Token 过期时间：
                {overview?.config.open_token_expires_at
                  ? formatTs(overview.config.open_token_expires_at)
                  : "自动管理"}
              </div>
            </div>

            <div className="cm-p115-row">
              <button
                type="button"
                className="cm-p115-btn"
                disabled={busy !== null}
                onClick={() => void handleRefreshOpen()}
              >
                <RefreshIcon width={14} height={14} />
                刷新 Token
              </button>
              <button
                type="button"
                className="cm-p115-btn"
                onClick={() => {
                  setOpenAppIdInput(overview?.config.open_app_id ?? "");
                  setEditingOpenAppId(true);
                }}
              >
                <EditIcon width={14} height={14} />
                更改 App ID / 重新授权
              </button>
            </div>
          </div>
        ) : (
          <div className="cm-p115-stack-sm">
            <label className="cm-p115-field">
              <span className="cm-p115-field__label">Client ID (App ID)</span>
              <input
                className="cm-p115-input cm-p115-mono"
                value={openAppIdInput}
                onChange={(e) => setOpenAppIdInput(e.target.value)}
                placeholder="输入 115 开放平台应用 App ID"
              />
              <span className="cm-p115-field__hint">
                填写 115 开放平台应用的 Client ID (App ID)，点击「保存并扫码授权」将自动保存并拉起官方 PKCE 扫码；若更换 App ID，需完成新扫码后新凭证才会生效。
              </span>
            </label>

            <div className="cm-p115-row">
              <button
                type="button"
                className="cm-p115-btn cm-p115-btn--primary"
                disabled={busy !== null || !openAppIdInput.trim()}
                onClick={() => void startOpenQrFlow()}
              >
                {busy === "open-qr" ? "生成中..." : "保存并扫码授权"}
              </button>
              <button
                type="button"
                className="cm-p115-btn"
                disabled={busy !== null || !openAppIdInput.trim()}
                onClick={() => void saveOpenAppIdOnly()}
              >
                仅保存 App ID
              </button>
              {hasOpen ? (
                <button
                  type="button"
                  className="cm-p115-btn cm-p115-btn--ghost"
                  onClick={() => {
                    stopOpenPoll();
                    setOpenQr(null);
                    setOpenQrStatus("");
                    setEditingOpenAppId(false);
                  }}
                >
                  取消
                </button>
              ) : null}
            </div>

            {openQr ? (
              <div className="cm-p115-qr-box">
                {openQr.qrcode_url ? (
                  <img
                    className="cm-p115-qr-img"
                    src={openQr.qrcode_url}
                    alt="115 Open API 授权二维码"
                  />
                ) : null}
                <span className="cm-p115-muted">
                  {openQrStatus || "请使用 115 App 扫码确认授权"}
                </span>
                <button
                  type="button"
                  className="cm-p115-btn cm-p115-btn--sm"
                  onClick={() => {
                    stopOpenPoll();
                    setOpenQr(null);
                    setOpenQrStatus("");
                  }}
                >
                  取消授权
                </button>
              </div>
            ) : null}
          </div>
        )}

        {overview?.capabilities.checkin_note ? (
          <div
            className="cm-p115-banner"
            data-tone={overview.capabilities.can_checkin ? "ok" : "warn"}
          >
            <span>能力说明：{overview.capabilities.checkin_note}</span>
          </div>
        ) : null}
      </section>
    </div>
  );
}
