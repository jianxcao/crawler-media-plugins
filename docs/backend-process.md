# 托管子进程插件（`runtime = "process"`）开发指南

除 `wasm32-wasip2` 沙箱插件外，`crawler-media` 还支持以**独立静态二进制进程**运行的托管子进程插件（`runtime = "process"`），通过 **Unix Domain Socket（UDS）上的单向 HTTP/1.1** 与宿主通信。

官方推荐技术栈为 **纯 Rust + [`crawler-process-plugin-sdk`](../packages/crawler-process-plugin-sdk)**（与主宿主仓库 `crawler-media/sdk/crawler-process-plugin-sdk` 保持同步；协议本身语言无关，任何能监听 UDS 并提供 HTTP 的语言均可实现）。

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

宿主拉起子进程时会清空无关环境变量，仅注入以下白名单变量（完整解析逻辑见 [`packages/crawler-process-plugin-sdk/src/env.rs`](../packages/crawler-process-plugin-sdk/src/env.rs)）：

| 环境变量 / CLI 参数 | 说明 |
|---|---|
| `CM_PLUGIN_ID` | 插件 ID（独立模式默认 `"standalone"`） |
| `CM_PLUGIN_VERSION` | 插件版本（独立模式默认 `"0.0.0"`） |
| `CM_PLUGIN_GENERATION` | 插件运行代际 `u64`（独立模式默认 `0`） |
| `CM_PLUGIN_SOCK` | 宿主分配的 UDS 路径（`/tmp/cm-psock/<hash12>.sock`） |
| `CM_PLUGIN_DATA_DIR` | 插件私有数据目录（建议插件在此独立维护 SQLite 库；独立模式默认 `./data`） |
| `CM_LIBRARY_ROOTS_JSON` | 已授权的宿主媒体库及多根目录列表 JSON（`Vec<LibraryRoots>`） |
| `CM_WRITABLE_DIRS_JSON` | 管理员已绑定的 `writable_dir_slots` 目录映射 JSON（`BTreeMap<String, Vec<PathBuf>>`） |
| `CM_PLUGIN_LISTEN` / `--listen <host:port>` | **仅独立模式**：未设置 `CM_PLUGIN_SOCK` 时回退为 TCP 监听地址 |

### 独立运行与本地调试

当未设置 `CM_PLUGIN_SOCK` 时，`PluginRuntimeEnv::from_env_and_args()` 支持 `--listen 127.0.0.1:PORT`（或 `CM_PLUGIN_LISTEN`），方便插件脱离宿主独立启动调试：

```sh
CM_PLUGIN_DATA_DIR=/tmp/my-plugin-standalone \
  ./target/debug/my-process-plugin --listen 127.0.0.1:19090
```

若插件自带前端页面，可像 [`plugins/pan115/dev-standalone.sh`](../plugins/pan115/dev-standalone.sh) 一样配合 Vite dev server 代理后端端口，并通过 `standalone.html` / `standalone-main.tsx` / `standalone-theme.css` 调试；注意将 `standalone-theme.css` 仅在 `standalone-main.tsx` 导入，避免污染宿主构建产物 `ui/assets/style.css`。在接口响应中可区分 `runtime_mode: "standalone" | "host"` 与 `suggested_public_base_url`，让 UI 在独立模式下自动隐藏宿主专属耦合文案。

### 最小代码骨架

```rust
use std::sync::Arc;
use axum::{Json, Router, http::StatusCode, routing::{get, post}};
use crawler_process_plugin_sdk::{
    ActionHub, HealthResponse, HostEvent, HostIdentity, PluginRuntimeEnv, serve_with_shutdown,
};

#[tokio::main]
async fn main() {
    let env = PluginRuntimeEnv::from_env_and_args().expect("valid plugin env");
    // 生产插件应实现持久化 ActionStore（如 SQLite），避免重启丢失未 Ack 动作
    let hub = ActionHub::default(); // 等价于 ActionHub::new(Arc::new(MemoryActionStore::default()))
    let app = Router::new()
        .route("/healthz", get(|| async { Json(HealthResponse::ok("0.1.0", 0)) }))
        .route("/events", post(|Json(_ev): Json<HostEvent>| async { StatusCode::ACCEPTED }))
        .route("/admin/me", get(|id: HostIdentity| async move {
            Json(serde_json::json!({ "user_id": id.user_id, "role": id.role }))
        }))
        .merge(hub.router());
    serve_with_shutdown(&env.listen, app, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
    .expect("serve");
}
```

### 事件与 Action 闭环
完整类型定义见 [`packages/crawler-process-plugin-sdk/src/protocol.rs`](../packages/crawler-process-plugin-sdk/src/protocol.rs)：

- **宿主推送事件（`POST /events`）**：按 `event_kind` 标签区分，插件必须按 `event_id` 幂等去重并尽快返回 `200`/`202`：
  - `transfer.completed` 包含 `library_id`、`root_id`、`file_id`、`file_revision`、`source_version`、`media_id`、`relative_path`、`local_path`、`file_count`、`total_bytes`、`is_strm`（`is_strm == true` 时上传插件应直接跳过避免循环触发）。
  - `host.libraries.updated`：宿主媒体库或其根路径变更时主动推送最新 `library_roots`。
- **插件出站动作（`ActionHub`）**：无需回调宿主；将动作持久化并入队后，SDK 自动暴露 `GET /actions/pending`、`GET /actions/stream`（SSE）与 `POST /actions/{action_id}/ack`：
  - `replace_with_strm`（需 `command:library.replace-with-strm`）：含 `library_id`、`root_id`、`file_id`、`file_revision`、`source_version`、`relative_path`、`strm_url`、`delete_local`、`expected_size_bytes`（可选，防覆盖竞态）。宿主原地把本地文件替换为 `.strm` 并保持单条媒体整理记录与续播进度。
  - `library_refresh`（需 `command:library.refresh`）：含 `library_id`、`root_id`、`relative_paths`，触发指定媒体库增量扫描。
- **Ack 回执（`ActionAckOutcome`）**：宿主按 `(plugin_id, action_id)` 在 `plugin_action_receipts` 中保证幂等，并回传 `applied`、`duplicate` 或 `rejected`（及可选 `detail`）。
- **持久化 `ActionStore` 与优雅停机**：生产插件必须实现 `ActionStore` trait（`try_push` / `pending_page` / `ack`）对接插件自己的 SQLite 表，并通过 `ActionHub::new(Arc::new(sqlite_store))` 构造；服务入口使用 `serve`（内置监听 `SIGTERM`/`SIGINT`）或 `serve_with_shutdown` 完成在途任务收尾并清理 `.sock` 文件。

由事件生成替换动作时，必须原样携带宿主文件 ID、修订号、源版本和根 ID。云端文件 ID 单独保管。生产插件应先持久化再返回成功，失败时让宿主重投。`ActionHub::try_enqueue` 只对新插入的动作发出 SSE。若动作和业务结果已在同一事务写入，提交成功后使用 `publish_committed`。同一 ID 不能更换载荷。

`GET /actions/pending` 接受 `limit`（默认 50，限制在 1 到 200）和可选的不透明 `cursor`，返回 `items` 和 `next_cursor`。按上一页返回的值继续读取，末页没有下一游标。无效游标返回 400，未知动作回执返回 404，相同结果和详情重放返回 200，冲突返回 409，存储不可用返回 503。断线后以持久待办为准。具体恢复边界见 [pan115 数据与恢复](../plugins/pan115/README.md)。

---

## 4. 安全与隔离约束

- **进程身份**：严格继承宿主 `UID`、`GID`、附加组与 `umask`；Linux 下附加 `PR_SET_NO_NEW_PRIVS` 与 `PR_SET_PDEATHSIG(SIGTERM)`。
- **执行信任（`plugin-process-trust`）**：原生子进程不受 Wasmtime 沙箱限制，安装后默认停用。管理员启用或升级前必须通过二次鉴权（`plugin-process-trust`）显式授予按包/二进制 SHA-256 绑定的执行信任；撤销信任或二进制哈希不匹配时宿主会立即停机并拒绝拉起。
- **独立 SQLite 与目录授权**：所有凭据、目录缓存、任务队列、签到与生活事件游标均存储在 `CM_PLUGIN_DATA_DIR` 下的独立 SQLite 库中，严禁直接访问宿主数据库。单文件上传转 `.strm` 只需 `library:read`；批量生成 `.strm` 或写副文件须使用管理员绑定的 `writable_dir_slots`（可按需绑定专用目录或直接绑定媒体库根目录）。
- **只读实例保护**：宿主处于只读租约状态时，绝不拉起任何 `process` 插件。
- **Header 与 Cookie 净化**：宿主转发请求前剥离 `Cookie`、`Authorization`、`Proxy-Authorization` 与客户端伪造的 `X-CM-*`；仅对鉴权路由注入可信身份头（与 [`extractors.rs`](../packages/crawler-process-plugin-sdk/src/extractors.rs) 一一对应）：`X-CM-User-Id`、`X-CM-Role`、`X-CM-Request-Id`、`X-CM-Plugin-Generation`，并保留 `User-Agent`/`Range`；禁止插件响应设置 `Set-Cookie`（直接返回 `502`）。
- **日志防爆盘**：`stdout`/`stderr` 由宿主异步持续排空，单行超长截断并按大小轮转写入 `<LOG_DIR>/plugins/<plugin_id>.log`（管理员可通过宿主进程日志接口查看尾部日志）。
- **卸载与重置**：宿主会先发送 `SIGTERM` 并 `wait()` 确认子进程完全退出，再清理 `CM_PLUGIN_DATA_DIR`。

---

## 5. 校验与打包

使用宿主自带的 CLI：

```sh
crawler-media plugin validate ./my-process-plugin
crawler-media plugin pack ./my-process-plugin --output ./dist/org.example.pan-0.1.0-linux-amd64.cmplugin
```

在本官方仓库中，`node scripts/build-all.mjs` 会自动识别 `runtime = "process"` 插件：构建 `plugins/<slug>/rust` release 二进制、复制到 `[process.binaries.<platform>].path`、回写 `plugin.toml` 的 `sha256` 并生成包含 `platforms` 映射的 `registry/index.json`（仅重建 UI/重新打包时可加 `--skip-process`）。多平台分发细节见[打包、校验与第三方仓库发布](./publishing.md)。

---

## 6. 官方参考实现

- **[`plugins/pan115/`](../plugins/pan115/)（`cm.pan115`）**：完整的纯 Rust 托管子进程插件参考实现，包含 Cookie + Open API 混合驱动、独立 SQLite 存储（目录缓存、上传队列、签到、生活事件、持久化 `ActionStore`）、`/admin/*` 管理接口、`/play/*` 公开 302 与 Range 流式代理、React 19 UI 及独立调试脚本 [`dev-standalone.sh`](../plugins/pan115/dev-standalone.sh)。
