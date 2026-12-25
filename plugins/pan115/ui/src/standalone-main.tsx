import "../../../../packages/plugin-ui-kit/src/style.css";
import "./style.css";

import { useEffect, useMemo, useState } from "react";
import { createRoot } from "react-dom/client";
import type { Json, PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

import Pan115Config from "./Config";
import Pan115Dashboard from "./Dashboard";
import Pan115Page from "./Page";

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

function StandaloneApp() {
  const host = useMemo(() => createStandaloneHost(), []);
  const [view, setView] = useState<ViewId>("page");
  const [healthy, setHealthy] = useState<"checking" | "ok" | "down">("checking");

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
    <div
      style={{
        minHeight: "100vh",
        padding: "20px 24px",
        background: "var(--bg, #f8fafc)",
        color: "var(--fg, #0f172a)",
        fontFamily:
          '-apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, "PingFang SC", "Microsoft YaHei", sans-serif',
      }}
    >
      <div style={{ maxWidth: 1180, margin: "0 auto" }} className="cm-p115-stack">
        <header
          style={{
            display: "flex",
            flexWrap: "wrap",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
            paddingBottom: 12,
            borderBottom: "1px solid var(--border, rgba(148, 163, 184, 0.35))",
          }}
        >
          <div className="cm-p115-row">
            <strong style={{ fontSize: 18 }}>115 网盘 STRM · 独立调试模式</strong>
            <span
              className="cm-plugin-status-pill"
              data-tone={healthy === "ok" ? "ok" : healthy === "down" ? "danger" : "neutral"}
            >
              {healthy === "ok"
                ? "后端已连接"
                : healthy === "down"
                  ? "后端未响应"
                  : "检测中..."}
            </span>
          </div>
          <nav className="cm-p115-row">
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
