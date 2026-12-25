import "./style.css";

import { useCallback, useEffect, useState } from "react";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, StatusPill } from "@crawler-media/plugin-ui-kit";

import {
  type LibraryUploadRule,
  type OverviewResponse,
  type PlayMode,
  fetchOverview,
  updateConfig,
} from "./api";

export default function Pan115Config({ host }: PluginSurfaceProps) {
  const [overview, setOverview] = useState<OverviewResponse | null>(null);
  const [publicBaseUrl, setPublicBaseUrl] = useState("");
  const [playMode, setPlayMode] = useState<PlayMode>("redirect");
  const [cacheTtl, setCacheTtl] = useState(600);
  const [qps, setQps] = useState(1.5);
  const [guardRatio, setGuardRatio] = useState(0.3);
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
      setPublicBaseUrl(data.config.strm.public_base_url);
      setPlayMode(data.config.strm.play_mode);
      setCacheTtl(data.config.strm.link_cache_ttl_secs);
      setQps(data.config.qps);
      setGuardRatio(data.config.strm.delete_guard_ratio);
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
      await updateConfig(host, {
        public_base_url: publicBaseUrl.trim(),
        play_mode: playMode,
        link_cache_ttl_secs: Number(cacheTtl) || 600,
        qps: Number(qps) || 1.5,
        delete_guard_ratio: Number(guardRatio) || 0.3,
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

  return (
    <div className="cm-p115-stack">
      {error ? <div className="cm-p115-error">{error}</div> : null}
      {message ? <div className="cm-p115-ok">{message}</div> : null}

      <Card
        title="115 播放与 STRM 设置"
        description="公网/局域网播放器访问 .strm 的基地址及直链模式"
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
        </div>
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
