import "./style.css";

import { useCallback, useEffect, useState } from "react";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";

import {
  type LibraryUploadRule,
  type OverviewResponse,
  type PlayMode,
  fetchOverview,
  updateConfig,
} from "./api";
import { Tooltip } from "./components/Tooltip";
import { CheckIcon, CloseIcon, PlusIcon, RefreshIcon, SlidersIcon, TrashIcon } from "./icons";

export default function Pan115Config({ host }: PluginSurfaceProps) {
  const [overview, setOverview] = useState<OverviewResponse | null>(null);
  const [openAppId, setOpenAppId] = useState("");
  const [publicBaseUrl, setPublicBaseUrl] = useState("");
  const [playMode, setPlayMode] = useState<PlayMode>("redirect");
  const [cacheTtl, setCacheTtl] = useState(600);
  const [dirCacheTtl, setDirCacheTtl] = useState(3600);
  const [qps, setQps] = useState(1.5);
  const [guardRatio, setGuardRatio] = useState(0.3);
  const [jumpDirsText, setJumpDirsText] = useState("");
  const [downloadSubtitles, setDownloadSubtitles] = useState(false);
  const [skipExistingStrm, setSkipExistingStrm] = useState(true);
  const [checkinEnabled, setCheckinEnabled] = useState(false);
  const [checkinHour, setCheckinHour] = useState(8);
  const [lifeEnabled, setLifeEnabled] = useState(false);
  const [lifePollSecs, setLifePollSecs] = useState(300);
  const [rules, setRules] = useState<LibraryUploadRule[]>([]);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);

  const load = useCallback(async () => {
    setError(null);
    try {
      const data = await fetchOverview(host);
      setOverview(data);
      setOpenAppId(data.config.open_app_id ?? "");
      setPublicBaseUrl(data.config.strm.public_base_url);
      setPlayMode(data.config.strm.play_mode);
      setCacheTtl(data.config.strm.link_cache_ttl_secs);
      setDirCacheTtl(data.config.strm.dir_cache_ttl_secs ?? 3600);
      setQps(data.config.qps);
      setGuardRatio(data.config.strm.delete_guard_ratio);
      setJumpDirsText((data.config.strm.jump_dirs ?? []).join(", "));
      setDownloadSubtitles(Boolean(data.config.strm.download_subtitles));
      setSkipExistingStrm(data.config.strm.skip_existing_strm ?? true);
      setCheckinEnabled(data.config.checkin.enabled);
      setCheckinHour(data.config.checkin.hour);
      setLifeEnabled(data.config.life_events.enabled);
      setLifePollSecs(data.config.life_events.poll_interval_secs);
      setRules(data.config.upload_rules);
    } catch (err) {
      setError((err as Error).message || "读取 115 插件配置失败");
    }
  }, [host]);

  useEffect(() => {
    void load();
  }, [load]);

  const handleSave = async () => {
    setSaving(true);
    setError(null);
    setMessage(null);
    try {
      const jumpDirs = jumpDirsText
        .split(/[,\n]/)
        .map((s) => s.trim())
        .filter(Boolean);
      await updateConfig(host, {
        open_app_id: openAppId.trim(),
        public_base_url: publicBaseUrl.trim(),
        play_mode: playMode,
        link_cache_ttl_secs: Number(cacheTtl) || 600,
        dir_cache_ttl_secs: Math.max(30, Number(dirCacheTtl) || 3600),
        qps: Number(qps) || 1.5,
        delete_guard_ratio: Number(guardRatio) || 0.3,
        jump_dirs: jumpDirs,
        download_subtitles: downloadSubtitles,
        skip_existing_strm: skipExistingStrm,
        upload_rules: rules,
        checkin: {
          enabled: checkinEnabled,
          hour: Math.max(0, Math.min(23, Number(checkinHour) || 8)),
        },
        life_events: {
          enabled: lifeEnabled,
          app: overview?.config.life_events.app ?? "web",
          poll_interval_secs: Math.max(30, Number(lifePollSecs) || 300),
        },
      });
      setMessage("配置已保存并热加载");
      await load();
    } catch (err) {
      setError((err as Error).message || "保存失败");
    } finally {
      setSaving(false);
    }
  };

  const addRule = () => {
    const firstLib = overview?.library_roots[0]?.library_id ?? "";
    setRules((prev) => [
      ...prev,
      {
        library_id: firstLib,
        enabled: true,
        target_dir: "/Movies",
        delete_local: true,
        min_size_bytes: 0,
      },
    ]);
  };

  const isStandalone = overview?.runtime_mode === "standalone";
  const suggestedBase = overview?.suggested_public_base_url ?? "";
  const showSyncBase = Boolean(suggestedBase && publicBaseUrl.trim() !== suggestedBase);
  const hasLibraries = (overview?.library_roots.length ?? 0) > 0;

  return (
    <div className="cm-p115-root cm-p115-stack">
      {error ? (
        <div className="cm-p115-banner" data-tone="danger" role="alert">
          <span>{error}</span>
          <Tooltip content="关闭提示">
            <button
              type="button"
              className="cm-p115-icon-btn"
              style={{ width: 22, height: 22 }}
              aria-label="关闭错误提示"
              onClick={() => setError(null)}
            >
              <CloseIcon width={13} height={13} />
            </button>
          </Tooltip>
        </div>
      ) : null}

      {message ? (
        <div className="cm-p115-banner" data-tone="ok" role="status">
          <span>{message}</span>
          <Tooltip content="关闭提示">
            <button
              type="button"
              className="cm-p115-icon-btn"
              style={{ width: 22, height: 22 }}
              aria-label="关闭提示"
              onClick={() => setMessage(null)}
            >
              <CloseIcon width={13} height={13} />
            </button>
          </Tooltip>
        </div>
      ) : null}

      <section className="cm-p115-panel">
        <div className="cm-p115-panel__head">
          <div>
            <h3 className="cm-p115-panel__title">
              <SlidersIcon />
              基础与播放
            </h3>
            <p className="cm-p115-panel__desc">
              控制 .strm 播放基地址、默认播放模式与全局过滤策略。目录映射规则请在「工作台 → STRM 映射」中维护。
            </p>
          </div>
          {overview ? (
            <div className="cm-p115-row">
              <span className="cm-p115-pill" data-tone={overview.capabilities.has_cookie ? "ok" : "warn"}>
                <span className="cm-p115-dot" data-tone={overview.capabilities.has_cookie ? "ok" : "warn"} />
                Cookie {overview.capabilities.has_cookie ? "已连接" : "未配置"}
              </span>
              <span className="cm-p115-pill" data-tone={overview.capabilities.has_open_api ? "ok" : "neutral"}>
                <span className="cm-p115-dot" data-tone={overview.capabilities.has_open_api ? "ok" : undefined} />
                OpenAPI {overview.capabilities.has_open_api ? "已授权" : "未配置"}
              </span>
            </div>
          ) : null}
        </div>

        <div className="cm-p115-two-col">
          <label className="cm-p115-field">
            <span className="cm-p115-field__label">Open API Client ID (App ID)</span>
            <input
              className="cm-p115-input cm-p115-mono"
              value={openAppId}
              onChange={(e) => setOpenAppId(e.target.value)}
              placeholder="请输入 115 开放平台 App ID"
            />
          </label>
          <label className="cm-p115-field">
            <span className="cm-p115-field__label">STRM 播放基地址</span>
            <div className="cm-p115-row" style={{ flexWrap: "nowrap" }}>
              <input
                className="cm-p115-input cm-p115-mono"
                value={publicBaseUrl}
                onChange={(e) => setPublicBaseUrl(e.target.value)}
                placeholder={suggestedBase || "http://127.0.0.1:18780"}
              />
              {showSyncBase ? (
                <Tooltip content={`填入当前运行环境的默认地址：${suggestedBase}`}>
                  <button
                    type="button"
                    className="cm-p115-btn cm-p115-btn--sm"
                    onClick={() => setPublicBaseUrl(suggestedBase)}
                  >
                    <RefreshIcon width={13} height={13} />
                    同步默认地址
                  </button>
                </Tooltip>
              ) : null}
            </div>
            <span className="cm-p115-field__hint">
              写入 .strm 文件的播放请求前缀，修改后仅影响新生成的 .strm。
            </span>
          </label>
          <label className="cm-p115-field">
            <span className="cm-p115-field__label">默认播放模式</span>
            <select
              className="cm-p115-select"
              value={playMode}
              onChange={(e) => setPlayMode(e.target.value as PlayMode)}
            >
              <option value="redirect">302 直链跳转（推荐）</option>
              <option value="proxy">流式代理（支持 Range）</option>
            </select>
          </label>
          <label className="cm-p115-field">
            <span className="cm-p115-field__label">全局排除目录（逗号或换行分隔）</span>
            <input
              className="cm-p115-input"
              value={jumpDirsText}
              onChange={(e) => setJumpDirsText(e.target.value)}
              placeholder="temp, trailers, movies/sample"
            />
          </label>
        </div>

        <div className="cm-p115-row" style={{ gap: 18 }}>
          <label className="cm-p115-check">
            <input
              type="checkbox"
              checked={skipExistingStrm}
              onChange={(e) => setSkipExistingStrm(e.target.checked)}
            />
            <span>默认跳过已存在的 .strm / 字幕</span>
          </label>
          <label className="cm-p115-check">
            <input
              type="checkbox"
              checked={downloadSubtitles}
              onChange={(e) => setDownloadSubtitles(e.target.checked)}
            />
            <span>默认同步下载同名字幕</span>
          </label>
        </div>
      </section>

      <section className="cm-p115-panel">
        <div className="cm-p115-panel__head">
          <div>
            <h3 className="cm-p115-panel__title">缓存与限流</h3>
            <p className="cm-p115-panel__desc">
              默认目录浏览走本地 SQLite 缓存，控制缓存 TTL、QPS 限流与批量删除保护阈值。
            </p>
          </div>
        </div>
        <div className="cm-p115-two-col">
          <label className="cm-p115-field">
            <span className="cm-p115-field__label">直链缓存 TTL（秒）</span>
            <input
              className="cm-p115-input cm-p115-mono"
              type="number"
              min={30}
              max={86400}
              value={cacheTtl}
              onChange={(e) => setCacheTtl(Number(e.target.value))}
            />
          </label>
          <label className="cm-p115-field">
            <span className="cm-p115-field__label">目录 DB 缓存 TTL（秒）</span>
            <input
              className="cm-p115-input cm-p115-mono"
              type="number"
              min={30}
              max={604800}
              value={dirCacheTtl}
              onChange={(e) => setDirCacheTtl(Number(e.target.value))}
            />
          </label>
          <label className="cm-p115-field">
            <span className="cm-p115-field__label">API 请求速率限制（QPS）</span>
            <input
              className="cm-p115-input cm-p115-mono"
              type="number"
              step={0.1}
              min={0.1}
              max={20}
              value={qps}
              onChange={(e) => setQps(Number(e.target.value))}
            />
          </label>
          <label className="cm-p115-field">
            <span className="cm-p115-field__label">清理保护阈值（0.01~1.0）</span>
            <input
              className="cm-p115-input cm-p115-mono"
              type="number"
              step={0.05}
              min={0.01}
              max={1}
              value={guardRatio}
              onChange={(e) => setGuardRatio(Number(e.target.value))}
            />
          </label>
        </div>
      </section>

      <section className="cm-p115-panel">
        <div className="cm-p115-panel__head">
          <div>
            <h3 className="cm-p115-panel__title">自动上传规则</h3>
            <p className="cm-p115-panel__desc">
              {isStandalone
                ? "独立模式下无需配置；接入媒体库服务后，可按库自动上传入库文件并原位转为 .strm。"
                : "匹配的媒体库在完成整理入库后自动上传到 115 并原位转为 .strm。"}
            </p>
          </div>
          {!isStandalone || rules.length > 0 ? (
            <button type="button" className="cm-p115-btn cm-p115-btn--sm" onClick={addRule}>
              <PlusIcon width={14} height={14} />
              新增规则
            </button>
          ) : null}
        </div>

        {rules.length === 0 ? (
          <div className="cm-p115-muted">
            {isStandalone ? "当前为独立运行模式，已省略自动上传规则。" : "暂未配置自动上传规则。"}
          </div>
        ) : (
          <div className="cm-p115-stack-sm">
            {rules.map((rule, idx) => (
              <div key={idx} className="cm-p115-rule-card">
                <div className="cm-p115-row">
                  <label className="cm-p115-check">
                    <input
                      type="checkbox"
                      checked={rule.enabled}
                      onChange={(e) =>
                        setRules((prev) =>
                          prev.map((r, i) => (i === idx ? { ...r, enabled: e.target.checked } : r)),
                        )
                      }
                    />
                    <span>启用</span>
                  </label>
                  {hasLibraries ? (
                    <select
                      className="cm-p115-select"
                      style={{ flex: 1, minWidth: 160 }}
                      value={rule.library_id}
                      onChange={(e) =>
                        setRules((prev) =>
                          prev.map((r, i) => (i === idx ? { ...r, library_id: e.target.value } : r)),
                        )
                      }
                    >
                      {(overview?.library_roots ?? []).map((lib) => (
                        <option key={lib.library_id} value={lib.library_id}>
                          {lib.name} ({lib.library_id})
                        </option>
                      ))}
                    </select>
                  ) : (
                    <input
                      className="cm-p115-input cm-p115-mono"
                      style={{ flex: 1, minWidth: 140 }}
                      value={rule.library_id}
                      placeholder="library_id"
                      onChange={(e) =>
                        setRules((prev) =>
                          prev.map((r, i) => (i === idx ? { ...r, library_id: e.target.value } : r)),
                        )
                      }
                    />
                  )}
                  <input
                    className="cm-p115-input cm-p115-mono"
                    style={{ flex: 1, minWidth: 160 }}
                    value={rule.target_dir}
                    placeholder="/Movies"
                    onChange={(e) =>
                      setRules((prev) =>
                        prev.map((r, i) => (i === idx ? { ...r, target_dir: e.target.value } : r)),
                      )
                    }
                  />
                  <label className="cm-p115-check">
                    <input
                      type="checkbox"
                      checked={rule.delete_local}
                      onChange={(e) =>
                        setRules((prev) =>
                          prev.map((r, i) =>
                            i === idx ? { ...r, delete_local: e.target.checked } : r,
                          ),
                        )
                      }
                    />
                    <span>删本地</span>
                  </label>
                  <Tooltip content="移除此上传规则">
                    <button
                      type="button"
                      className="cm-p115-icon-btn cm-p115-icon-btn--danger"
                      aria-label="移除规则"
                      onClick={() => setRules((prev) => prev.filter((_, i) => i !== idx))}
                    >
                      <TrashIcon width={15} height={15} />
                    </button>
                  </Tooltip>
                </div>
              </div>
            ))}
          </div>
        )}
      </section>

      <section className="cm-p115-panel">
        <div className="cm-p115-panel__head">
          <div>
            <h3 className="cm-p115-panel__title">签到与生活事件轮询</h3>
            <p className="cm-p115-panel__desc">
              两项能力均依赖 Cookie 通道；具体哪些目录响应生活事件请在「STRM 映射」规则上勾选。
            </p>
          </div>
        </div>
        <div className="cm-p115-two-col">
          <div className="cm-p115-stack-sm">
            <label className="cm-p115-check">
              <input
                type="checkbox"
                checked={checkinEnabled}
                onChange={(e) => setCheckinEnabled(e.target.checked)}
              />
              <span>启用每日自动积分签到</span>
            </label>
            <label className="cm-p115-field">
              <span className="cm-p115-field__label">每日签到小时（0~23，附随机抖动）</span>
              <input
                className="cm-p115-input cm-p115-mono"
                type="number"
                min={0}
                max={23}
                value={checkinHour}
                onChange={(e) => setCheckinHour(Number(e.target.value))}
              />
            </label>
          </div>
          <div className="cm-p115-stack-sm">
            <label className="cm-p115-check">
              <input
                type="checkbox"
                checked={lifeEnabled}
                onChange={(e) => setLifeEnabled(e.target.checked)}
              />
              <span>启用生活事件增量轮询</span>
            </label>
            <label className="cm-p115-field">
              <span className="cm-p115-field__label">轮询间隔（秒，≥30）</span>
              <input
                className="cm-p115-input cm-p115-mono"
                type="number"
                min={30}
                value={lifePollSecs}
                onChange={(e) => setLifePollSecs(Number(e.target.value))}
              />
            </label>
          </div>
        </div>
      </section>

      <div className="cm-p115-between">
        <span className="cm-p115-faint">保存后立即热加载，无需重启插件进程。</span>
        <button
          type="button"
          className="cm-p115-btn cm-p115-btn--primary"
          disabled={saving}
          onClick={() => void handleSave()}
        >
          <CheckIcon width={14} height={14} />
          {saving ? "保存中..." : "保存配置"}
        </button>
      </div>
    </div>
  );
}
