import "./style.css";

import { useCallback, useEffect, useState } from "react";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatusPill } from "@crawler-media/plugin-ui-kit";

import {
  type LibraryUploadRule,
  type OverviewResponse,
  type PlayMode,
  type StrmScheduleRule,
  type StrmSyncMode,
  fetchOverview,
  updateConfig,
} from "./api";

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
  const [schedules, setSchedules] = useState<StrmScheduleRule[]>([]);
  const [checkinEnabled, setCheckinEnabled] = useState(false);
  const [checkinHour, setCheckinHour] = useState(8);
  const [lifeEnabled, setLifeEnabled] = useState(false);
  const [lifePollSecs, setLifePollSecs] = useState(300);
  const [syncCloudDir, setSyncCloudDir] = useState("");
  const [syncLibraryId, setSyncLibraryId] = useState("");
  const [strmOutputDir, setStrmOutputDir] = useState("");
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
      setSchedules(data.config.strm_schedules ?? []);
      setCheckinEnabled(data.config.checkin.enabled);
      setCheckinHour(data.config.checkin.hour);
      setLifeEnabled(data.config.life_events.enabled);
      setLifePollSecs(data.config.life_events.poll_interval_secs);
      setSyncCloudDir(data.config.life_events.sync_cloud_dir);
      setSyncLibraryId(data.config.life_events.sync_library_id);
      setStrmOutputDir(data.config.life_events.strm_output_dir);
      setRules(data.config.upload_rules);
    } catch (err) {
      setError((err as Error).message || "读取 115 插件配置失败（请确认插件已启动并获信任）");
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
        strm_schedules: schedules,
        upload_rules: rules,
        checkin: { enabled: checkinEnabled, hour: Math.max(0, Math.min(23, Number(checkinHour) || 8)) },
        life_events: {
          enabled: lifeEnabled,
          app: overview?.config.life_events.app ?? "web",
          poll_interval_secs: Math.max(30, Number(lifePollSecs) || 300),
          sync_cloud_dir: syncCloudDir.trim(),
          sync_library_id: syncLibraryId.trim(),
          sync_root_id: overview?.config.life_events.sync_root_id ?? "",
          strm_output_dir: strmOutputDir.trim(),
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

  const addSchedule = () => {
    setSchedules((prev) => [
      ...prev,
      {
        id: `sched-${Date.now()}`,
        name: "电影库同步",
        enabled: true,
        mode: "cache",
        cloud_cid: "0",
        cloud_dir: "/Movies",
        output_dir: overview?.writable_dirs[0] ?? "",
        library_id: overview?.library_roots[0]?.library_id ?? "",
        root_id: "",
        prune_stale: false,
        download_subtitles: false,
        interval_minutes: 120,
      },
    ]);
  };

  return (
    <div className="cm-p115-stack">
      {error ? <div className="cm-p115-error">{error}</div> : null}
      {message ? <div className="cm-p115-ok">{message}</div> : null}

      <Card
        title="115 播放、缓存与 STRM 设置"
        description="默认目录浏览与缓存优先 STRM 同步均走本地 pan115_catalog.db，未命中或过期时再回源 115"
        actions={
          overview ? (
            <div className="cm-p115-row">
              <StatusPill
                label={overview.capabilities.has_cookie ? "Cookie 已配置" : "未配置 Cookie"}
                tone={overview.capabilities.has_cookie ? "ok" : "warn"}
              />
              <StatusPill
                label={overview.capabilities.has_open_api ? "OpenAPI 已授权" : "未授权 OpenAPI"}
                tone={overview.capabilities.has_open_api ? "ok" : "neutral"}
              />
            </div>
          ) : undefined
        }
      >
        <div className="cm-p115-two-col">
          <label className="cm-p115-field">
            <span>Open API Client ID (App ID)</span>
            <input
              className="cm-p115-input"
              value={openAppId}
              onChange={(e) => setOpenAppId(e.target.value)}
              placeholder="请输入 115 开放平台 App ID"
            />
          </label>
          <label className="cm-p115-field">
            <span>宿主访问基地址（写入 .strm URL）</span>
            <input
              className="cm-p115-input"
              value={publicBaseUrl}
              onChange={(e) => setPublicBaseUrl(e.target.value)}
              placeholder="http://192.168.1.10:18765"
            />
          </label>
          <label className="cm-p115-field">
            <span>播放模式</span>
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
            <span>直链缓存 TTL（秒）</span>
            <input
              className="cm-p115-input"
              type="number"
              min={30}
              max={86400}
              value={cacheTtl}
              onChange={(e) => setCacheTtl(Number(e.target.value))}
            />
          </label>
          <label className="cm-p115-field">
            <span>目录 DB 缓存 TTL（秒）</span>
            <input
              className="cm-p115-input"
              type="number"
              min={30}
              max={604800}
              value={dirCacheTtl}
              onChange={(e) => setDirCacheTtl(Number(e.target.value))}
            />
          </label>
          <label className="cm-p115-field">
            <span>删除保护阈值（0.01~1.0）</span>
            <input
              className="cm-p115-input"
              type="number"
              step={0.05}
              min={0.01}
              max={1}
              value={guardRatio}
              onChange={(e) => setGuardRatio(Number(e.target.value))}
            />
          </label>
          <label className="cm-p115-field">
            <span>API 请求速率限制（QPS）</span>
            <input
              className="cm-p115-input"
              type="number"
              step={0.1}
              min={0.1}
              max={20}
              value={qps}
              onChange={(e) => setQps(Number(e.target.value))}
            />
          </label>
          <label className="cm-p115-field">
            <span>排除目录（逗号或换行分隔，支持段名或前缀）</span>
            <input
              className="cm-p115-input"
              value={jumpDirsText}
              onChange={(e) => setJumpDirsText(e.target.value)}
              placeholder="temp, trailers, movies/sample"
            />
          </label>
          <div className="cm-p115-row" style={{ alignItems: "flex-end", paddingBottom: 4 }}>
            <label className="cm-p115-row">
              <input
                type="checkbox"
                checked={skipExistingStrm}
                onChange={(e) => setSkipExistingStrm(e.target.checked)}
              />
              <span>跳过已存在的 .strm / 字幕</span>
            </label>
            <label className="cm-p115-row">
              <input
                type="checkbox"
                checked={downloadSubtitles}
                onChange={(e) => setDownloadSubtitles(e.target.checked)}
              />
              <span>同步下载同名字幕</span>
            </label>
          </div>
        </div>
      </Card>

      <Card
        title="定时 STRM 同步任务"
        description="按设定间隔自动执行批量 STRM 同步（最低 15 分钟）"
        actions={
          <button type="button" className="cm-p115-btn" onClick={addSchedule}>
            新增定时任务
          </button>
        }
      >
        {schedules.length === 0 ? (
          <div className="cm-p115-muted">暂未配置定时 STRM 同步任务。</div>
        ) : (
          <div className="cm-p115-stack">
            {schedules.map((s, idx) => (
              <div key={s.id} className="cm-p115-row">
                <input
                  type="checkbox"
                  checked={s.enabled}
                  onChange={(e) =>
                    setSchedules((prev) =>
                      prev.map((it, i) => (i === idx ? { ...it, enabled: e.target.checked } : it)),
                    )
                  }
                />
                <input
                  className="cm-p115-input"
                  style={{ width: 120 }}
                  value={s.name}
                  placeholder="任务名"
                  onChange={(e) =>
                    setSchedules((prev) =>
                      prev.map((it, i) => (i === idx ? { ...it, name: e.target.value } : it)),
                    )
                  }
                />
                <select
                  className="cm-p115-select"
                  style={{ width: 110 }}
                  value={s.mode}
                  onChange={(e) =>
                    setSchedules((prev) =>
                      prev.map((it, i) => (i === idx ? { ...it, mode: e.target.value as StrmSyncMode } : it)),
                    )
                  }
                >
                  <option value="cache">缓存优先</option>
                  <option value="api">强制实时</option>
                  <option value="db">仅本地缓存</option>
                </select>
                <input
                  className="cm-p115-input"
                  style={{ width: 130 }}
                  value={s.cloud_dir}
                  placeholder="/Movies"
                  onChange={(e) =>
                    setSchedules((prev) =>
                      prev.map((it, i) => (i === idx ? { ...it, cloud_dir: e.target.value } : it)),
                    )
                  }
                />
                <input
                  className="cm-p115-input"
                  style={{ width: 160 }}
                  value={s.output_dir}
                  placeholder="STRM 输出目录"
                  onChange={(e) =>
                    setSchedules((prev) =>
                      prev.map((it, i) => (i === idx ? { ...it, output_dir: e.target.value } : it)),
                    )
                  }
                />
                <input
                  className="cm-p115-input"
                  style={{ width: 80 }}
                  type="number"
                  min={15}
                  value={s.interval_minutes}
                  title="间隔（分钟）"
                  onChange={(e) =>
                    setSchedules((prev) =>
                      prev.map((it, i) =>
                        i === idx ? { ...it, interval_minutes: Number(e.target.value) || 120 } : it,
                      ),
                    )
                  }
                />
                <label className="cm-p115-row cm-p115-muted">
                  <input
                    type="checkbox"
                    checked={s.download_subtitles}
                    onChange={(e) =>
                      setSchedules((prev) =>
                        prev.map((it, i) =>
                          i === idx ? { ...it, download_subtitles: e.target.checked } : it,
                        ),
                      )
                    }
                  />
                  字幕
                </label>
                <button
                  type="button"
                  className="cm-p115-btn"
                  onClick={() => setSchedules((prev) => prev.filter((_, i) => i !== idx))}
                >
                  移除
                </button>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Card
        title="自动上传规则"
        description="收到 transfer.completed 后，匹配的媒体库自动上传到 115 并通知宿主原地转为 .strm"
        actions={
          <button type="button" className="cm-p115-btn" onClick={addRule}>
            新增规则
          </button>
        }
      >
        {rules.length === 0 ? (
          <div className="cm-p115-muted">暂未配置自动上传规则，可点击右上角新增。</div>
        ) : (
          <div className="cm-p115-stack">
            {rules.map((rule, idx) => (
              <div key={idx} className="cm-p115-row">
                <input
                  type="checkbox"
                  checked={rule.enabled}
                  onChange={(e) =>
                    setRules((prev) =>
                      prev.map((r, i) => (i === idx ? { ...r, enabled: e.target.checked } : r)),
                    )
                  }
                />
                <input
                  className="cm-p115-input"
                  style={{ width: 150 }}
                  value={rule.library_id}
                  placeholder="library_id"
                  onChange={(e) =>
                    setRules((prev) =>
                      prev.map((r, i) => (i === idx ? { ...r, library_id: e.target.value } : r)),
                    )
                  }
                />
                <input
                  className="cm-p115-input"
                  style={{ width: 180 }}
                  value={rule.target_dir}
                  placeholder="/Movies"
                  onChange={(e) =>
                    setRules((prev) =>
                      prev.map((r, i) => (i === idx ? { ...r, target_dir: e.target.value } : r)),
                    )
                  }
                />
                <label className="cm-p115-row cm-p115-muted">
                  <input
                    type="checkbox"
                    checked={rule.delete_local}
                    onChange={(e) =>
                      setRules((prev) =>
                        prev.map((r, i) => (i === idx ? { ...r, delete_local: e.target.checked } : r)),
                      )
                    }
                  />
                  删本地
                </label>
                <button
                  type="button"
                  className="cm-p115-btn"
                  onClick={() => setRules((prev) => prev.filter((_, i) => i !== idx))}
                >
                  移除
                </button>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Card title="每日签到与生活事件" description="两项能力均仅支持 115 Cookie 通道">
        <div className="cm-p115-two-col">
          <div className="cm-p115-stack">
            <label className="cm-p115-row">
              <input
                type="checkbox"
                checked={checkinEnabled}
                onChange={(e) => setCheckinEnabled(e.target.checked)}
              />
              <span>启用每日自动积分签到</span>
            </label>
            <label className="cm-p115-field">
              <span>每日签到小时（0~23，附带随机抖动）</span>
              <input
                className="cm-p115-input"
                type="number"
                min={0}
                max={23}
                value={checkinHour}
                onChange={(e) => setCheckinHour(Number(e.target.value))}
              />
            </label>
          </div>
          <div className="cm-p115-stack">
            <label className="cm-p115-row">
              <input
                type="checkbox"
                checked={lifeEnabled}
                onChange={(e) => setLifeEnabled(e.target.checked)}
              />
              <span>启用生活事件增量轮询</span>
            </label>
            <label className="cm-p115-field">
              <span>轮询间隔（秒，≥30）</span>
              <input
                className="cm-p115-input"
                type="number"
                min={30}
                value={lifePollSecs}
                onChange={(e) => setLifePollSecs(Number(e.target.value))}
              />
            </label>
            <label className="cm-p115-field">
              <span>同步网盘根目录（可选）</span>
              <input
                className="cm-p115-input"
                value={syncCloudDir}
                onChange={(e) => setSyncCloudDir(e.target.value)}
                placeholder="/Movies"
              />
            </label>
            <label className="cm-p115-field">
              <span>同步写入 STRM 目录（须在授权可写目录内）</span>
              <input
                className="cm-p115-input"
                value={strmOutputDir}
                onChange={(e) => setStrmOutputDir(e.target.value)}
                placeholder={overview?.writable_dirs[0] ?? "/data/strm"}
              />
            </label>
          </div>
        </div>
      </Card>

      <ActionBar
        primary={
          <button
            type="button"
            className="cm-p115-btn cm-p115-btn-primary"
            disabled={saving}
            onClick={() => void handleSave()}
          >
            {saving ? "保存中..." : "保存配置"}
          </button>
        }
      />
    </div>
  );
}
