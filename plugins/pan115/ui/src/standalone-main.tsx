import "../../../../packages/plugin-ui-kit/src/style.css";
import "./standalone-theme.css";
import "./style.css";

import { useEffect, useMemo, useState } from "react";
import { createRoot } from "react-dom/client";
import type { Json, PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

import Pan115Config from "./Config";
import Pan115Dashboard from "./Dashboard";
import Pan115Page from "./Page";
import { CloudIcon, MoonIcon, SunIcon } from "./icons";

function createStandaloneHost(): PluginHostSDK {
  const endpoint: PluginHostSDK["endpoint"] = {
    async request(endpointId, input) {
      const cleanPath = endpointId.startsWith("/") ? endpointId : `/${endpointId}`;
      const params = new URLSearchParams(input.query ?? {});
      const qs = params.toString();
      const url = qs ? `${cleanPath}?${qs}` : cleanPath;
      const method = input.method ?? "GET";
      const headers: Record<string, string> = { Accept: "application/json" };
      let body: string | undefined;
      if (input.body !== undefined && method !== "GET") {
        headers["Content-Type"] = "application/json";
        body = JSON.stringify(input.body);
      }
      const resp = await fetch(url, {
        method,
        headers,
        body,
        signal: input.signal,
      });
      const text = await resp.text();
      let parsed: unknown = null;
      if (text) {
        try {
          parsed = JSON.parse(text);
        } catch {
          parsed = text;
        }
      }
      if (!resp.ok) {
        const msg =
          typeof parsed === "object" && parsed && "error" in parsed
            ? String((parsed as { error: unknown }).error)
            : `HTTP ${resp.status}: ${text || resp.statusText}`;
        throw new Error(msg);
      }
      return parsed as Json;
    },
  };

  return {
    endpoint,
  } as unknown as PluginHostSDK;
}

type ViewId = "page" | "config" | "dashboard";
type ThemeId = "silver" | "paper";

function StandaloneApp() {
  const host = useMemo(() => createStandaloneHost(), []);
  const [view, setView] = useState<ViewId>("page");
  const [theme, setTheme] = useState<ThemeId>(() => {
    try {
      return window.localStorage.getItem("cm-p115-theme") === "paper" ? "paper" : "silver";
    } catch {
      return "silver";
    }
  });
  const [healthy, setHealthy] = useState<"checking" | "ok" | "down">("checking");

  useEffect(() => {
    if (theme === "paper") {
      document.documentElement.setAttribute("data-theme", "paper");
    } else {
      document.documentElement.removeAttribute("data-theme");
    }
    try {
      window.localStorage.setItem("cm-p115-theme", theme);
    } catch {
      // ignore storage errors
    }
  }, [theme]);

  useEffect(() => {
    let active = true;
    const ping = () => {
      fetch("/healthz")
        .then((r) => {
          if (active) setHealthy(r.ok ? "ok" : "down");
        })
        .catch(() => {
          if (active) setHealthy("down");
        });
    };
    ping();
    const id = window.setInterval(ping, 5000);
    return () => {
      active = false;
      window.clearInterval(id);
    };
  }, []);

  return (
    <div className="cm-p115-shell">
      <div className="cm-p115-shell__inner">
        <header className="cm-p115-shell__header">
          <div className="cm-p115-shell__brand">
            <span className="cm-p115-shell__mark">
              <CloudIcon width={17} height={17} />
            </span>
            <div>
              <h1 className="cm-p115-shell__title">115 网盘 STRM</h1>
              <p className="cm-p115-shell__sub">独立运行模式 · 宿主双主题预览</p>
            </div>
            <span
              className="cm-p115-pill"
              data-tone={healthy === "ok" ? "ok" : healthy === "down" ? "danger" : undefined}
            >
              <span
                className="cm-p115-dot"
                data-tone={healthy === "ok" ? "ok" : healthy === "down" ? "danger" : undefined}
              />
              {healthy === "ok"
                ? "后端已连接"
                : healthy === "down"
                  ? "后端未响应"
                  : "检测中..."}
            </span>
          </div>

          <div className="cm-p115-row">
            <nav className="cm-p115-tabs" aria-label="视图切换">
              {(
                [
                  ["page", "工作台"],
                  ["config", "设置"],
                  ["dashboard", "仪表盘"],
                ] as Array<[ViewId, string]>
              ).map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  className="cm-p115-tab"
                  data-active={view === id ? "true" : "false"}
                  onClick={() => setView(id)}
                >
                  {label}
                </button>
              ))}
            </nav>

            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--sm"
              aria-label={theme === "silver" ? "切换到浅色纸感主题" : "切换到深色银玻璃主题"}
              onClick={() => setTheme((t) => (t === "silver" ? "paper" : "silver"))}
            >
              {theme === "silver" ? <SunIcon width={14} height={14} /> : <MoonIcon width={14} height={14} />}
              <span>{theme === "silver" ? "纸感浅色" : "银玻璃暗色"}</span>
            </button>
          </div>
        </header>

        <main>
          {view === "page" ? <Pan115Page host={host} surfaceId="page" /> : null}
          {view === "config" ? <Pan115Config host={host} surfaceId="config" /> : null}
          {view === "dashboard" ? <Pan115Dashboard host={host} surfaceId="dashboard" /> : null}
        </main>
      </div>
    </div>
  );
}

const rootEl = document.getElementById("root");
if (rootEl) {
  createRoot(rootEl).render(<StandaloneApp />);
}
