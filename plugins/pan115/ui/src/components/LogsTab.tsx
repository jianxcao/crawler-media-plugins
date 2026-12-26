import { useCallback, useEffect, useMemo, useState } from "react";
import type { PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

import {
  type PluginLogEntry,
  clearPluginLogs,
  copyToClipboard,
  fetchPluginLogLevel,
  fetchPluginLogs,
  setPluginLogLevel,
} from "../api";
import { CopyIcon, RefreshIcon, SearchIcon, TerminalIcon, TrashIcon } from "../icons";
import { Tooltip } from "./Tooltip";

const LEVEL_FILTERS = ["ALL", "INFO", "WARN", "ERROR", "DEBUG"] as const;
type LevelFilter = (typeof LEVEL_FILTERS)[number];

function formatLogTime(tsMs: number): { short: string; full: string } {
  const d = new Date(tsMs);
  if (Number.isNaN(d.getTime())) return { short: "—", full: "—" };
  const pad = (n: number, len = 2) => String(n).padStart(len, "0");
  const short = `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`;
  const full = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${short}`;
  return { short, full };
}

function levelTone(level: string): "danger" | "warn" | "info" | "muted" {
  switch (level.toUpperCase()) {
    case "ERROR":
      return "danger";
    case "WARN":
      return "warn";
    case "INFO":
      return "info";
    default:
      return "muted";
  }
}

export function LogsTab({
  host,
  onError,
  onMessage,
}: {
  host: PluginHostSDK;
  onError: (msg: string | null) => void;
  onMessage: (msg: string | null) => void;
}) {
  const [items, setItems] = useState<PluginLogEntry[]>([]);
  const [total, setTotal] = useState(0);
  const [level, setLevel] = useState<LevelFilter>("ALL");
  const [query, setQuery] = useState("");
  const [newestFirst, setNewestFirst] = useState(true);
  const [autoRefresh, setAutoRefresh] = useState(true);
  const [loading, setLoading] = useState(false);
  const [runtimeLevel, setRuntimeLevel] = useState<"info" | "debug">("info");
  const [levelBusy, setLevelBusy] = useState(false);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const res = await fetchPluginLogs(host, {
        limit: 300,
        level,
        q: query,
      });
      setItems(res.items);
      setTotal(res.total);
    } catch (err) {
      onError((err as Error).message || "读取运行日志失败");
    } finally {
      setLoading(false);
    }
  }, [host, level, query, onError]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    fetchPluginLogLevel(host)
      .then((res) => {
        setRuntimeLevel(res.level.toLowerCase() === "debug" ? "debug" : "info");
      })
      .catch(() => {
        // ignore if unsupported
      });
  }, [host]);

  const handleToggleRuntimeLevel = async () => {
    const next = runtimeLevel === "debug" ? "info" : "debug";
    setLevelBusy(true);
    try {
      const res = await setPluginLogLevel(host, next);
      const effective = res.level.toLowerCase() === "debug" ? "debug" : "info";
      setRuntimeLevel(effective);
      onMessage(`已切换插件运行日志级别为 ${effective.toUpperCase()}`);
      await load();
    } catch (err) {
      onError((err as Error).message || "切换日志级别失败");
    } finally {
      setLevelBusy(false);
    }
  };

  useEffect(() => {
    if (!autoRefresh) return;
    const timer = window.setInterval(() => {
      void load();
    }, 3000);
    return () => window.clearInterval(timer);
  }, [autoRefresh, load]);

  const displayed = useMemo(
    () => (newestFirst ? [...items].reverse() : items),
    [items, newestFirst],
  );

  const handleCopy = async () => {
    const text = displayed
      .map((entry) => {
        const { full } = formatLogTime(entry.ts_ms);
        const kvs = entry.fields.map((f) => `${f.key}=${f.value}`).join(" ");
        return `${full} ${entry.level} ${entry.message}${kvs ? ` ${kvs}` : ""}`;
      })
      .join("\n");
    if (!text) return;
    const ok = await copyToClipboard(text);
    if (ok) {
      onMessage(`已复制 ${displayed.length} 条日志`);
    } else {
      onError("复制日志失败");
    }
  };

  const handleClear = async () => {
    try {
      await clearPluginLogs(host);
      setItems([]);
      setTotal(0);
      onMessage("已清空内存运行日志");
    } catch (err) {
      onError((err as Error).message || "清空日志失败");
    }
  };

  return (
    <section className="cm-p115-card cm-p115-stack">
      <div className="cm-p115-between" style={{ flexWrap: "wrap", gap: 10 }}>
        <div className="cm-p115-row" style={{ gap: 8 }}>
          <TerminalIcon width={16} height={16} />
          <h3 className="cm-p115-card__title" style={{ margin: 0 }}>
            运行日志
          </h3>
          <span className="cm-p115-pill" data-tone="muted">
            {displayed.length === total ? `${total} 条` : `${displayed.length} / ${total} 条`}
          </span>
        </div>

        <div className="cm-p115-row" style={{ gap: 6, flexWrap: "wrap" }}>
          <Tooltip content="动态切换插件进程日志级别（无需重启）">
            <button
              type="button"
              className="cm-p115-btn"
              disabled={levelBusy}
              data-active={runtimeLevel === "debug" ? "true" : "false"}
              onClick={() => void handleToggleRuntimeLevel()}
            >
              <span>日志级别：{runtimeLevel.toUpperCase()}</span>
            </button>
          </Tooltip>

          <button
            type="button"
            className="cm-p115-btn"
            data-active={autoRefresh ? "true" : "false"}
            onClick={() => setAutoRefresh((v) => !v)}
          >
            <span
              className="cm-p115-dot"
              data-tone={autoRefresh ? "ok" : "muted"}
              aria-hidden="true"
            />
            <span>{autoRefresh ? "自动刷新中" : "自动刷新已关"}</span>
          </button>

          <button
            type="button"
            className="cm-p115-btn"
            onClick={() => setNewestFirst((v) => !v)}
          >
            {newestFirst ? "最新在前" : "时间正序"}
          </button>

          <Tooltip content="立即刷新日志">
            <button
              type="button"
              className="cm-p115-btn"
              disabled={loading}
              onClick={() => void load()}
            >
              <RefreshIcon width={13} height={13} />
              <span>刷新</span>
            </button>
          </Tooltip>

          <Tooltip content="复制当前展示日志">
            <button
              type="button"
              className="cm-p115-btn"
              disabled={displayed.length === 0}
              onClick={() => void handleCopy()}
            >
              <CopyIcon width={13} height={13} />
              <span>复制</span>
            </button>
          </Tooltip>

          <Tooltip content="清空当前进程内存日志（不影响磁盘日志文件）">
            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--danger"
              disabled={items.length === 0}
              onClick={() => void handleClear()}
            >
              <TrashIcon width={13} height={13} />
              <span>清空</span>
            </button>
          </Tooltip>
        </div>
      </div>

      <div className="cm-p115-log-toolbar">
        <div className="cm-p115-log-levels" role="group" aria-label="日志级别筛选">
          {LEVEL_FILTERS.map((lvl) => (
            <button
              key={lvl}
              type="button"
              className="cm-p115-log-level-btn"
              data-active={level === lvl ? "true" : "false"}
              data-tone={lvl === "ALL" ? "info" : levelTone(lvl)}
              onClick={() => setLevel(lvl)}
            >
              {lvl === "ALL" ? "全部" : lvl}
            </button>
          ))}
        </div>

        <div className="cm-p115-search-wrap" style={{ maxWidth: 320 }}>
          <SearchIcon width={13} height={13} />
          <input
            type="search"
            className="cm-p115-input"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索日志内容、路径或字段…"
            aria-label="搜索运行日志"
          />
        </div>
      </div>

      <div className="cm-p115-log-viewer" role="log" aria-live="polite">
        {displayed.length === 0 ? (
          <div className="cm-p115-empty" style={{ minHeight: 240 }}>
            <TerminalIcon width={24} height={24} />
            <span>{query || level !== "ALL" ? "没有匹配的日志记录" : "暂无运行日志"}</span>
          </div>
        ) : (
          displayed.map((entry) => {
            const { short, full } = formatLogTime(entry.ts_ms);
            const tone = levelTone(entry.level);
            return (
              <div key={entry.id} className="cm-p115-log-row" data-tone={tone}>
                <span className="cm-p115-log-time cm-p115-mono" title={full}>
                  {short}
                </span>
                <span className="cm-p115-log-badge" data-tone={tone}>
                  {entry.level}
                </span>
                <div className="cm-p115-log-body">
                  <span className="cm-p115-log-msg">{entry.message || "—"}</span>
                  {entry.fields.length > 0 ? (
                    <span className="cm-p115-log-fields">
                      {entry.fields.map((f, idx) => (
                        <span key={`${entry.id}-${f.key}-${idx}`} className="cm-p115-log-kv">
                          <span className="cm-p115-log-kv__k">{f.key}</span>
                          <span className="cm-p115-log-kv__v">{f.value}</span>
                        </span>
                      ))}
                    </span>
                  ) : null}
                </div>
              </div>
            );
          })
        )}
      </div>
    </section>
  );
}
