# 托管子进程插件（`runtime = "process"`）开发指南

除 `wasm32-wasip2` 沙箱插件外，`crawler-media` 还支持以**独立静态二进制进程**运行的托管子进程插件（`runtime = "process"`），通过 **Unix Domain Socket（UDS）上的单向 HTTP/1.1** 与宿主通信。

官方推荐技术栈为 **纯 Rust + [`crawler-process-plugin-sdk`](https://github.com/jianxcao/crawler-media/tree/main/sdk/crawler-process-plugin-sdk)**（协议语言无关，任何能监听 UDS 并提供 HTTP 的语言均可实现）。

---

## 1. 何时选择 WASM vs 独立进程

| 维度 | `runtime = "wasm"`（默认） | `runtime = "process"` |
|---|---|---|
| 典型场景 | PT 签到、刷流策略、站点统计、订阅提醒、Indexer | 网盘挂载/上传/转 STRM、302 跳转、流式 Range 代理、独立 SQLite 库 |
| 运行环境 | Wasmtime 沙箱（零特权） | 宿主拉起的独立子进程（继承宿主 UID/GID/附加组/umask） |
| 通信方式 | WIT Component Model | UDS HTTP/1.1（`/tmp/cm-psock/<hash12>.sock`，权限 `0600`） |
| 包体上限 | `16 MiB` | `64 MiB`（建议按平台分别打包发布） |
| 安全确认 | 安装权限审核 | 权限审核 + **详情页管理员显式授予进程执行信任** |

---

## 2. `plugin.toml` 清单格式

每个 `.cmplugin` 归档根目录必须包含 `plugin.toml`：

```toml
manifest_version = 1
id = "org.example.pan"
name = "示例网盘插件"
version = "0.1.0"
api = "1.0.0"
runtime = "process"
license = "MIT"
authors = ["your-name"]
description = "基于 UDS 的独立进程插件示例。"
config_schema = "schemas/config.schema.json"
state_schema = 1

[process]
health_path = "/healthz"
startup_timeout_secs = 15
drain_timeout_secs = 10
max_restart_attempts = 5
writable_dir_slots = ["strm_output"]

[process.binaries.linux-amd64]
path = "bin/example-linux-amd64"
sha256 = "<64 位小写十六进制 SHA-256>"

[[components]]
id = "main"
entry = "process"
world = "process-plugin"
permissions = [
  "library:read",
  "events:transfer.completed",
  "command:library.replace-with-strm",
  "command:library.refresh",
  "endpoints",
  "endpoints:public",
  "endpoints:external-redirect",
]

[[components.events]]
id = "transfer.completed"

[[components.endpoints]]
id = "admin"
method = "ANY"
path = "/admin/*"
auth = "admin"
input_schema = "{}"
capabilities = []

[[components.endpoints]]
id = "play"
method = "GET"
path = "/play/*"
auth = "public"
allow_external_redirect = true
streaming = true
input_schema = "{}"
capabilities = []
```

### 关键字段说明
- `runtime = "process"`：启用托管子进程运行时（未指定时默认 `"wasm"`）。
- `[process]`：
  - `health_path`：健康检查 HTTP 路径（如 `"/healthz"`），返回 `{ "status": "ok", "version": "...", "active_jobs": 0, "drainable": true }`。
  - `startup_timeout_secs` / `drain_timeout_secs` / `max_restart_attempts`：启动探活超时、优雅停机等待、`5` 分钟窗口内最大崩溃重启次数（超限进入 `degraded` 熔断）。
  - `writable_dir_slots`：可选；声明需要由管理员绑定的可写目录槽位（可绑定媒体库根目录或自定义目录）。
  - `[process.binaries.<platform>]`：支持 `linux-amd64`、`linux-arm64`、`darwin-arm64`，打包与启动时均校验 SHA-256；归档内仅声明过的二进制允许保留可执行位，宿主落盘时会剥离 `setuid`/`setgid` 并 `chmod 0700`。
- `[[components.events]]`：订阅宿主领域事件（需同时在 `permissions` 声明对应 `events:<id>`，**无需** WASM 时代的 `hooks:<id>`）。
- `[[components.endpoints]]`：
  - `auth = "admin"` / `"user"`：经宿主 `/api/v1/plugins/{id}/endpoints/*` 鉴权后流式转发至 UDS。
  - `auth = "public"`：仅限 `GET`/`HEAD` 且需 `endpoints:public` 授权，经 `/api/v1/plugins/{id}/public/*` 无 Cookie 转发（适合外部播放器 302 播放与 Range 代理）。
  - `allow_external_redirect = true`：需同时声明 `endpoints:external-redirect`，才允许返回外部 `http://`/`https://` `Location`。
  - `input_schema = "{}"`：允许内联空对象 schema，避免为每个透传端点单独创建 JSON 文件。

---

## 3. 使用纯 Rust SDK（`crawler-process-plugin-sdk`）

宿主拉起子进程时会清空无关环境变量，仅注入以下白名单变量：

| 环境变量 | 说明 |
|---|---|
| `CM_PLUGIN_ID` / `CM_PLUGIN_VERSION` / `CM_PLUGIN_GENERATION` | 插件标识、版本与代数 |
| `CM_PLUGIN_SOCK` | 宿主分配的 UDS 路径（`/tmp/cm-psock/<hash12>.sock`） |
| `CM_PLUGIN_DATA_DIR` | 插件私有数据目录（建议插件独立维护自己的 SQLite 库） |
| `CM_PLUGIN_CONFIG_JSON` | 当前已校验配置 JSON |
| `CM_LIBRARY_ROOTS_JSON` | 宿主媒体库及多根目录列表 |
| `CM_WRITABLE_DIRS_JSON` | 已绑定的 `writable_dir_slots` 目录映射 |
| `CM_PLUGIN_LOG_LEVEL` | 日志级别 |

### 独立运行与本地调试

当未设置 `CM_PLUGIN_SOCK` 时，`PluginRuntimeEnv::from_env_and_args()` 支持 `--listen 127.0.0.1:PORT`（或 `CM_PLUGIN_LISTEN`），方便插件脱离宿主独立启动调试：

```sh
./target/debug/my-process-plugin --listen 127.0.0.1:19090
```

### 最小代码骨架

```rust
use axum::{Json, Router, http::StatusCode, routing::{get, post}};
use crawler_process_plugin_sdk::{
    ActionHub, HealthResponse, HostEvent, HostIdentity, PluginRuntimeEnv, serve,
};

#[tokio::main]
async fn main() {
    let env = PluginRuntimeEnv::from_env_and_args().expect("valid plugin env");
    let hub = ActionHub::default();
    let app = Router::new()
        .route("/healthz", get(|| async { Json(HealthResponse::ok("0.1.0", 0)) }))
        .route("/events", post(|Json(_ev): Json<HostEvent>| async { StatusCode::ACCEPTED }))
        .route("/admin/me", get(|id: HostIdentity| async move {
            Json(serde_json::json!({ "user_id": id.user_id, "role": id.role }))
        }))
        .merge(hub.router());
    serve(&env.listen, app).await.expect("serve");
}
```

### 事件与 Action 闭环
- 宿主通过 `POST /events` 推送 `HostEvent` JSON 信封（含 `event_kind`、`event_id`、`schema_version`、`occurred_at` 及业务字段；`transfer.completed` 额外包含 `is_strm` 标记）。
- 插件无需回调宿主，只需把待执行动作写入 `ActionHub`（自动暴露 `GET /actions/pending`、`GET /actions/stream`、`POST /actions/{id}/ack`）：
  - `replace_with_strm`（需 `command:library.replace-with-strm`）：宿主原地把本地媒体文件替换为 `.strm` 并保持单条入库记录；
  - `library_refresh`（需 `command:library.refresh`）：宿主入队指定媒体库增量扫描。
- 宿主按 `(plugin_id, action_id)` 在 `plugin_action_receipts` 中保证幂等，并回传 `ack`。

---

## 4. 安全与隔离约束

- **进程身份**：严格继承宿主 `UID`、`GID`、附加组与 `umask`；Linux 下附加 `PR_SET_NO_NEW_PRIVS` 与 `PR_SET_PDEATHSIG(SIGTERM)`。
- **只读实例保护**：宿主处于只读租约状态时，绝不拉起任何 `process` 插件。
- **Header 与 Cookie 净化**：宿主转发请求前剥离 `Cookie`、`Authorization`、`Proxy-Authorization` 与客户端伪造的 `X-CM-*`；注入可信 `X-CM-Plugin-Id`、`X-CM-User-Id`、`X-CM-User-Role`、`X-CM-Request-Id` 并保留 `User-Agent`/`Range`；禁止插件响应设置 `Set-Cookie`（直接返回 `502`）。
- **日志防爆盘**：`stdout`/`stderr` 由宿主接管，单行截断 `8 KiB`，按 `5 MiB × 3` 轮转至 `<data_dir>/logs/plugins/<plugin_id>.log`。
- **卸载与重置**：宿主会先发送 `SIGTERM` 并 `wait()` 确认子进程完全退出，再清理 `CM_PLUGIN_DATA_DIR`。

---

## 5. 校验与打包

使用宿主自带的 CLI：

```sh
crawler-media plugin validate ./my-process-plugin
crawler-media plugin pack ./my-process-plugin --output ./dist/org.example.pan-0.1.0-linux-amd64.cmplugin
```

多平台分发时在 `registry/index.json` 中使用 `runtime: "process"` 与 `platforms` 字段，详见[打包、校验与第三方仓库发布](./publishing.md)。
