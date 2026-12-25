import { useEffect, useRef, useState } from "react";
import type { PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

import {
  type CapabilitySummary,
  type CookieQrSession,
  type OpenQrSession,
  type OverviewResponse,
  type QrAppOption,
  exchangeCookieQr,
  exchangeOpenQr,
  fetchCookieQrApps,
  pollCookieQr,
  pollOpenQr,
  refreshOpenToken,
  setManualCookie as saveManualCookieApi,
  startCookieQr,
  startOpenQr,
  updateConfig,
} from "../api";
import { CheckIcon, KeyIcon, RefreshIcon } from "../icons";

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
  const [cookieQr, setCookieQr] = useState<CookieQrSession | null>(null);
  const [cookieQrStatus, setCookieQrStatus] = useState("");
  const [manualCookie, setManualCookie] = useState("");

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
      handleCapabilitiesHint(res.capabilities, "Cookie 已保存");
      await onChanged();
    } catch (err) {
      onError((err as Error).message || "保存 Cookie 失败");
    } finally {
      setBusy(null);
    }
  };

  const saveOpenAppId = async () => {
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
      onMessage("Open API Client ID 已保存");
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

        {hasCookie && overview?.config.cookie_preview ? (
          <div className="cm-p115-preview">
            <span className="cm-p115-faint">当前 Cookie 摘要</span>
            <span className="cm-p115-mono">{overview.config.cookie_preview}</span>
          </div>
        ) : null}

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
            {busy === "cookie-qr" ? "生成中..." : "扫码登录"}
          </button>
        </div>

        {cookieQr ? (
          <div className="cm-p115-qr-box">
            {cookieQr.qrcode_url ? (
              <img className="cm-p115-qr-img" src={cookieQr.qrcode_url} alt="115 Cookie 登录二维码" />
            ) : null}
            <span className="cm-p115-muted">{cookieQrStatus || "请使用 115 App 扫描二维码"}</span>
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

        <hr className="cm-p115-divider" />

        <label className="cm-p115-field">
          <span className="cm-p115-field__label">手动粘贴 Cookie</span>
          <textarea
            className="cm-p115-textarea cm-p115-mono"
            rows={2}
            value={manualCookie}
            onChange={(e) => setManualCookie(e.target.value)}
            placeholder="UID=...; CID=...; SEID=..."
          />
        </label>
        <div className="cm-p115-between">
          <span className="cm-p115-faint">建议优先使用 Android / TV 端扫码以解锁签到与生活事件。</span>
          <button
            type="button"
            className="cm-p115-btn"
            disabled={busy !== null || !manualCookie.trim()}
            onClick={() => void saveManualCookie()}
          >
            <CheckIcon />
            保存 Cookie
          </button>
        </div>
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

        <label className="cm-p115-field">
          <span className="cm-p115-field__label">Client ID (App ID)</span>
          <div className="cm-p115-row" style={{ flexWrap: "nowrap" }}>
            <input
              className="cm-p115-input cm-p115-mono"
              value={openAppIdInput}
              onChange={(e) => setOpenAppIdInput(e.target.value)}
              placeholder="输入 115 开放平台应用 App ID"
            />
            <button
              type="button"
              className="cm-p115-btn"
              disabled={busy !== null}
              onClick={() => void saveOpenAppId()}
            >
              保存
            </button>
          </div>
          <span className="cm-p115-field__hint">在 115 开放平台创建应用后填入 Client ID。</span>
        </label>

        <div className="cm-p115-row">
          <button
            type="button"
            className="cm-p115-btn cm-p115-btn--primary"
            disabled={busy !== null || !openAppIdInput.trim()}
            onClick={() => void startOpenQrFlow()}
          >
            {busy === "open-qr" ? "生成中..." : "PKCE 扫码授权"}
          </button>
          <button
            type="button"
            className="cm-p115-btn"
            disabled={busy !== null || !hasOpen}
            onClick={() => void handleRefreshOpen()}
          >
            <RefreshIcon />
            刷新 Token
          </button>
        </div>

        {openQr ? (
          <div className="cm-p115-qr-box">
            {openQr.qrcode_url ? (
              <img className="cm-p115-qr-img" src={openQr.qrcode_url} alt="115 Open API 授权二维码" />
            ) : null}
            <span className="cm-p115-muted">{openQrStatus || "请使用 115 App 扫码确认授权"}</span>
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

        {overview?.capabilities.checkin_note ? (
          <div className="cm-p115-banner" data-tone={overview.capabilities.can_checkin ? "ok" : "warn"}>
            <span>状态说明：{overview.capabilities.checkin_note}</span>
          </div>
        ) : null}
      </section>
    </div>
  );
}
