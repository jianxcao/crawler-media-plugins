# AI 插件开发完整指南（WASM & Process 双运行时）

本文档是面向 AI 编程助手（Codex / Claude Code / Cursor / Antigravity 等）的单文件权威契约速查手册。当你被要求为 `crawler-media` 从零设计、编写、修改或审查一个 `.cmplugin` 插件时，严格以本文件和本仓实际源码为唯一事实来源，**不要凭猜测编造字段名、环境变量或权限字符串**。

---

## 1. 运行时选型与核心不变量

| 维度 | `runtime = "wasm"`（默认） | `runtime = "process"` |
|---|---|---|
| 适用场景 | 定时任务、PT 签到、刷流策略、数据统计、订阅提醒、Indexer、Hook 门控、轻量只读 API | 网盘上传/秒传/挂载、302 直链/Range 视频代理、大文件读写、独立 SQLite 数据库 |
| 产物形态 | `components/*.wasm`（`wasm32-wasip2` Component） | `bin/<name>-<platform>`（静态可执行文件，按 `linux-amd64` / `linux-arm64` / `darwin-arm64`） |
| 包体上限 | `16 MiB` | `64 MiB` |
| 通信机制 | WIT Component Model（`wit/`，`crawler:plugin@1.0.0`） | 单向 HTTP/1.1 over UDS（`/tmp/cm-psock/<hash12>.sock`，`0600`） |
| 安全模型 | Wasmtime 零特权沙箱 + 权限清单确认 | 继承宿主 `UID`/`GID`/附加组/`umask` + 权限确认 + 管理员 `plugin-process-trust` 二次鉴权 |
| 端点能力 | 仅 `auth = "admin" \| "user"`，1 MiB 上限，禁外部重定向 | 支持 `admin` / `user` / `public`（仅 `GET`/`HEAD`）、流式透传、按权限允许外部 302 |

### 全局硬不变量（违反即拒绝打包或加载）
1. **无签名密钥**：禁止生成/声明任何 `.minisig`、`signature_url`、公私钥、插件 secrets 或信任库；完整性仅依赖 HTTPS + SHA-256。
2. **宿主不感知云盘**：所有网盘凭据、目录缓存、上传队列、签到与生活事件、`.strm` URL 前缀及代理模式全部留在 `process` 插件自身与 `CM_PLUGIN_DATA_DIR` 独立 SQLite 内。
3. **禁止写死宿主后端地址**：插件前端始终通过 `host` SDK（`@crawler-media/plugin-ui-sdk`）与宿主交互；独立调试页通过 Vite 同源代理访问。
4. **插件 ID 命名**：第三方插件用反向域名（如 `org.example.myplugin`），避免占用官方保留前缀 `cm.*` / `builtin.*`。

---

## 2. `plugin.toml` 完整权威模板

### 2.1 WASM 插件模板（`task-plugin` + 可选 `endpoint-plugin`）

```toml
manifest_version = 1
id = "org.example.demo"
name = "示例 WASM 插件"
version = "0.1.0"
api = "1.0.0"
license = "MIT"
authors = ["your-name"]
description = "一句话描述插件用途。"
config_schema = "schemas/config.schema.json"
state_schema = 1

[[components]]
id = "runner"
entry = "components/demo_task.wasm"
world = "crawler:plugin/task-plugin@1.0.0"
permissions = [
  "kv",
  "read:sites",
  "command:notify.send",
]

[[components.tasks]]
id = "sync"
input_schema = "schemas/task.schema.json"
concurrency_key = "sync"

[components.tasks.schedule]
kind = "interval"
seconds = 3600

# 可选：若 UI 需要查询聚合数据或手动刷新，可加第二个 endpoint-plugin 组件共享同一插件 KV
[[components]]
id = "api"
entry = "components/demo_api.wasm"
world = "crawler:plugin/endpoint-plugin@1.0.0"
permissions = [
  "endpoints",
  "kv",
  "read:sites",
]

[[components.endpoints]]
id = "summary"
method = "GET"
path = "/summary"
auth = "admin"
input_schema = "schemas/empty.schema.json"
capabilities = ["read:sites"]

[ui]
kind = "federation-react"
contract = "1.0.0"
remote_name = "orgExampleDemo"        # 全局唯一驼峰名，与 vite.config.mjs 一致
entry = "ui/assets/remoteEntry.js"
asset_manifest = "ui/asset-manifest.json"
react = "19.3.0"
react_dom = "19.3.0"
capabilities = ["read:sites", "task:run:sync"]

[[ui.surfaces]]
id = "config"
kind = "config"
expose = "./Config"
title = "插件设置"
icon = "sliders"

[[ui.surfaces]]
id = "page"
kind = "page"
expose = "./Page"
title = "插件面板"
icon = "activity"

[[ui.surfaces]]
id = "app"
kind = "app"
expose = "./App"
title = "插件工作台"
icon = "gauge"

[[ui.surfaces]]
id = "dashboard"
kind = "dashboard"
expose = "./Dashboard"
title = "插件概览"
icon = "check-circle"
```

### 2.2 托管子进程插件模板（`runtime = "process"`）

```toml
manifest_version = 1
id = "org.example.pan"
name = "示例网盘插件"
version = "0.1.0"
api = "1.0.0"
runtime = "process"
license = "MIT"
authors = ["your-name"]
description = "托管子进程插件模板。"
config_schema = "schemas/config.schema.json"
state_schema = 1

[process]
health_path = "/healthz"
startup_timeout_secs = 15             # 1..=60
drain_timeout_secs = 15               # 1..=300
max_restart_attempts = 5              # 0..=10
writable_dir_slots = ["strm_output"]  # 可选：需管理员绑定的可写目录槽位

[process.binaries.darwin-arm64]       # 支持 linux-amd64 / linux-arm64 / darwin-arm64
path = "bin/example-darwin-arm64"
sha256 = "<64 位小写十六进制 SHA-256>"

[[components]]
id = "main"
entry = "process"
world = "process-plugin"
permissions = [
  "library:read",
  "events:transfer.completed",
  "events:host.libraries.updated",
  "command:library.replace-with-strm",
  "command:library.refresh",
  "endpoints",
  "endpoints:public",
  "endpoints:external-redirect",
]

[[components.events]]
id = "transfer.completed"

[[components.events]]
id = "host.libraries.updated"

[[components.endpoints]]
id = "admin"
method = "ANY"
path = "/admin/*"
auth = "admin"
streaming = true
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

---

## 3. JSON Schema 硬规则

宿主与 `scripts/verify-dist.mjs` 均会校验所有 `schemas/*.json`：
1. 顶层必须 `"type": "object"`，且显式声明 `"additionalProperties": false`。
2. 每个字段的 `"type"` 必须是**单一字符串**（`"string"` / `"integer"` / `"number"` / `"boolean"` / `"array"` / `"object"`），**禁止**数组联合类型（如 `["string", "null"]`）。
3. `process` 插件的透传端点可使用内联 `input_schema = "{}"`；WASM 端点建议指向 `schemas/empty.schema.json`。

合法示例：
```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "enabled": { "type": "boolean", "title": "启用", "default": true }
  }
}
```

---

## 4. WASM 契约速查（[`wit/`](../wit/)）

### 4.1 7 种 WIT World（[`wit/worlds.wit`](../wit/worlds.wit)）
所有 World 默认 `include base`（`runtime`、`clock`、`config`、`log`）与 `include reads`（`kv`、`blob`、`site`、`subscribe`、`library`、`download`、`history`、`catalog`、`operations`）：

| World | 必须导出 | 额外导入 |
|---|---|---|
| `crawler:plugin/task-plugin@1.0.0` | `lifecycle`, `tasks` | `http`, `commands`, `boost`, `indexer-cache` |
| `crawler:plugin/hook-plugin@1.0.0` | `lifecycle`, `hooks` | `http`, `notify`, `boost` |
| `crawler:plugin/indexer-plugin@1.0.0` | `lifecycle`, `indexer` | `http`, `browser` |
| `crawler:plugin/maintenance-plugin@1.0.0` | `lifecycle`, `maintenance` | `http`, `browser` |
| `crawler:plugin/endpoint-plugin@1.0.0` | `lifecycle`, `endpoints` | `http`, `commands`, `boost`, `indexer-cache` |
| `crawler:plugin/list-plugin@1.0.0` | `lifecycle`, `lists` | `http` |
| `crawler:plugin/channel-plugin@1.0.0` | `lifecycle`, `channels` | `http` |

### 4.2 关键 WIT 记录精确字段（[`wit/types.wit`](../wit/types.wit)）
- `task-input`: `{ task-id: string, validated-input: string, job-id: string, attempt: u32 }`
- `task-outcome`: **`{ partial: bool, progress: u32, operation-ids: list<string>, summary: string }`**（没有 `status` 或 `next_cursor` 字段！）
- `endpoint-request`: `{ method: string, path: string, query: list<header>, body: list<u8> }`
- `endpoint-response`: `{ status: u16, headers: list<header>, body: list<u8> }`
- `command-request`: `{ action: command, idempotency-key: string, expected-revision: option<u64> }`
- `gate-decision`: `variant { allow, abstain, reject(string), defer(tuple<u64, string>) }`
- `api-error`: `{ code: error-code, message: string, detail: option<error-detail>, retry-after-ms: option<u64>, operation-id: option<string> }`
- `health-state`: `variant { healthy, degraded(string) }`

### 4.3 常用 `permissions` 精确字符串
- 存储/网络/浏览器：`kv`、`blob`、`http`、`http:site-auth`、`browser:search`、`browser:maintenance`
- 只读：`read:sites`、`read:subscribes`、`read:library`、`read:downloads`、`read:history`、`read:boost`、`read:catalog`
- 端点：`endpoints`（WASM 仅支持此项；`endpoints:public` 和 `endpoints:external-redirect` 仅限 `process`）
- 钩子：`hooks:<hook_id>`（如 `hooks:download.before`）
- 命令：`command:site.maintenance`（父权限，覆盖 `check-in` 与 `verify-session`）、`command:site.check-in`、`command:site.verify-session`、`command:notify.send`、`command:boost.run`、`command:indexer.search`、`command:indexer.rss`、`command:library.refresh`、`command:schedule.set`、`command:schedule.disable`、`command:downloader.add`、`command:downloader.control`、`command:downloader.delete-task`、`command:downloader.prepare-cleanup`、`command:downloader.delete-files`
- **绝对禁止**：`"config"`（隐式能力，声明即报错）。

### 4.4 Rust `wasm32-wasip2` 固定依赖与结构
- `edition = "2024"`、`crate-type = ["cdylib"]`、独立的 `[workspace]`（防止被父仓吞并）。
- 固定版本：`wit-bindgen = { version = "=0.63.0", default-features = false, features = ["macros", "realloc"] }`、`dlmalloc = { version = "=0.2.13", features = ["global"] }`。
- `#![cfg_attr(target_arch = "wasm32", no_std)]` + `extern crate alloc;`，纯业务放 `src/logic.rs`，guest 绑定放 `#[cfg(target_arch = "wasm32")] mod guest`；直接复制 [`plugins/checkin/wasm/src/lib.rs`](../plugins/checkin/wasm/src/lib.rs) 中的 `ALLOC`、`panic_handler`、`memcmp` 与 `cabi_realloc`。
- 复制仓根 [`wit/`](../wit/) 到 `wasm/wit/`。

---

## 5. Process Plugin SDK 速查（[`packages/crawler-process-plugin-sdk`](../packages/crawler-process-plugin-sdk)）

### 5.1 环境变量与 CLI 参数（精确列表，见 [`env.rs`](../packages/crawler-process-plugin-sdk/src/env.rs)）
| 变量 / 参数 | 字段 | 独立模式默认值 |
|---|---|---|
| `CM_PLUGIN_ID` | `env.plugin_id` | `"standalone"` |
| `CM_PLUGIN_VERSION` | `env.version` | `"0.0.0"` |
| `CM_PLUGIN_GENERATION` | `env.generation` (`u64`) | `0` |
| `CM_PLUGIN_SOCK` | `env.listen = ListenTarget::Unix(path)` | 未设置时检查 `--listen` / `CM_PLUGIN_LISTEN` |
| `CM_PLUGIN_DATA_DIR` | `env.data_dir` (`PathBuf`) | `./data` |
| `CM_LIBRARY_ROOTS_JSON` | `env.library_roots` (`Vec<LibraryRoots>`) | `[]` |
| `CM_WRITABLE_DIRS_JSON` | `env.writable_dirs` (`BTreeMap<String, Vec<PathBuf>>`) | `{}` |
| `CM_PLUGIN_LISTEN` 或 `--listen <host:port>` | `env.listen = ListenTarget::Tcp(addr)` | 仅未设置 `CM_PLUGIN_SOCK` 时生效 |

> 不存在 `CM_PLUGIN_CONFIG_JSON` 或 `CM_PLUGIN_LOG_LEVEL`，插件配置存储在插件自己的 `CM_PLUGIN_DATA_DIR` 内。

### 5.2 宿主注入身份头（精确名称，见 [`extractors.rs`](../packages/crawler-process-plugin-sdk/src/extractors.rs)）
仅在鉴权路由（`/endpoints/*`）注入，使用 `HostIdentity` extractor 读取：
- `X-CM-User-Id`（必填，缺失返 `401`）
- `X-CM-Role`（必填，缺失返 `401`）
- `X-CM-Request-Id`（可选）
- `X-CM-Plugin-Generation`（可选，`u64`）

响应头中**禁止**出现 `Set-Cookie`（宿主会直接返 `502`）。

### 5.3 协议结构体（精确定义，见 [`protocol.rs`](../packages/crawler-process-plugin-sdk/src/protocol.rs)）
- `HealthResponse`: `{ status: "ok"|"starting"|"draining"|"degraded", version, active_jobs, drainable, detail? }`（返回自 `[process].health_path`）。
- `HostEvent`（`POST /events`，`#[serde(tag = "event_kind")]`）：
  - `"transfer.completed"`: `event_id`, `schema_version`, `occurred_at`, `library_id`, `root_id?`, `media_id`, `relative_path`, `local_path?`, `file_count`, `total_bytes`, `is_strm`
  - `"host.libraries.updated"`: `event_id`, `schema_version`, `occurred_at`, `library_roots`
- `PluginAction`（`ActionHub` 自动挂载 `GET /actions/stream`、`GET /actions/pending`、`POST /actions/{action_id}/ack`，`#[serde(tag = "kind")]`）：
  - `"replace_with_strm"`: `action_id`, `library_id`, `root_id?`, `relative_path`, `strm_url`, `delete_local`, `expected_size_bytes?`
  - `"library_refresh"`: `action_id`, `library_id`, `root_id?`, `relative_paths`
- `ActionAckRequest`: `{ outcome: "applied" | "duplicate" | "rejected", detail?: string }`

### 5.4 持久化 `ActionStore` 与优雅停机
- 生产代码**不要**只用 `ActionHub::default()`（内存队列），应实现 `ActionStore` trait（`push` / `pending` / `ack`）对接插件 SQLite 表，再传给 `ActionHub::new(Arc::new(sqlite_store))`。
- 启动服务器使用 `serve(&env.listen, app)` 或 `serve_with_shutdown(&env.listen, app, shutdown_fut)`：Unix 模式下自动 `0700` 建父目录、清理旧文件、`bind`、`chmod 0600`，退出时删除 `.sock`。

---

## 6. UI 微组件契约速查（[`packages/plugin-ui-sdk`](../packages/plugin-ui-sdk/src/contracts.ts)）

### 6.1 Surface 导出与 Props
组件默认导出接收 `PluginSurfaceProps`：`{ host: PluginHostSDK, surfaceId: string, config?: PluginConfigController }`。
`config` 控制器仅在 `kind = "config"` surface 提供（`values`、`schemaRevision`、`revision`、`editable`、`onDraftChange`、`save`）。

### 6.2 `PluginHostSDK` 核心方法
- `host.supports(cap)`
- `host.environment.get()` / `subscribe(cb)`
- `host.catalogs.list(kind, page)`
- `host.query(name, input)`（如 `"sites.list"`、`"downloads.list"`、`"libraries.list"`、`"checkin.receipts"`、`"boost.snapshot"`、`"handles.resolve"`、`"files.selection"`、`"indexer.cached"`）
- `host.objects.resolve(kind, id, revision?)`
- `host.commands.submit(kind, payload, { expectedRevision, idempotencyKey })`
- `host.operations.get(id)` / `host.operations.watch(id, listener)`（终态用 `isTerminalOperation`）
- `host.endpoint.request(endpointIdOrPath, { method, query, body, signal })`（WASM `endpoint-plugin` 与 `process` 插件通用）
- `host.tasks.list(page)` / `run(taskId, input, writeOpts)` / `receipts(taskId, page)`
- `host.downloads.add(...)` / `cleanup({ owned_task_handles, mode })`
- `host.ui.toast(...)` / `confirm(...)` / `dialog(...)`
- `host.navigation.open(route, params)`

### 6.3 `vite.config.mjs` 必照抄配置（参照 [`plugins/pan115/ui/vite.config.mjs`](../plugins/pan115/ui/vite.config.mjs)）
- `base: "./"`、`cssCodeSplit: false`、`sourcemap: false`、`outDir: "ui-dist/ui"`
- `assetFileNames` 将 CSS 固定输出为 `assets/style.css`
- `federation({ name: "<remote_name>", filename: "assets/remoteEntry.js", exposes: {...}, dts: false, manifest: false, shared: { ... } })`
- **`shared` 中以下 5 项必须全部设为 `{ singleton: true, requiredVersion: "...", import: false }`**：
  `react` (`19.3.0`)、`react-dom` (`19.3.0`)、`react/jsx-runtime` (`19.3.0`)、`@crawler-media/plugin-ui-sdk` (`1.0.0`)、`@crawler-media/plugin-ui-kit` (`1.0.0`)
- 宿主双主题语义 CSS 变量：`--bg`、`--surface-sidebar`、`--surface-main`、`--surface-raised`、`--surface-inset`、`--line`、`--line-strong`、`--text`、`--text-muted`、`--text-faint`、`--accent`、`--accent-soft`、`--glass-fill`、`--ok`、`--info`、`--warn`、`--danger`。
- 若提供 `standalone.html` 调试模式，`standalone-theme.css` **只能**在 `standalone-main.tsx` 导入。

---

## 7. AI 最容易犯的 12 个错误（防幻觉清单）

| 常见错误 | 正确做法 |
|---|---|
| 1. 在 `permissions` 里写 `"config"` | 删除；`config` / `log` / `clock` / `runtime` 是隐式基础能力 |
| 2. `TaskOutcome` 写成 `{ status, summary: Some(...), next_cursor }` | 用 `{ partial: bool, progress: u32, operation_ids: Vec<String>, summary: String }` |
| 3. JSON Schema 写 `"type": ["string", "null"]` 或省略 `"additionalProperties": false` | 必须单一字符串 `"type"` 且顶层 `"additionalProperties": false` |
| 4. 为插件添加 `.minisig`、公钥/私钥、`signature_url` 或 secrets | 禁止；只保留 HTTPS + SHA-256 + 管理员授权 |
| 5. 在 `process` 插件里读 `CM_PLUGIN_CONFIG_JSON` / `CM_PLUGIN_LOG_LEVEL` | 不存在；配置存插件自有 `CM_PLUGIN_DATA_DIR` SQLite |
| 6. 在 `process` 插件里读 `X-CM-Plugin-Id` / `X-CM-User-Role` | 用 `HostIdentity` 或精确头名 `X-CM-User-Id`、`X-CM-Role`、`X-CM-Request-Id`、`X-CM-Plugin-Generation` |
| 7. 在 `runtime = "wasm"` 端点配 `auth = "public"` 或 `allow_external_redirect = true` | 仅 `runtime = "process"` 支持，且须声明 `endpoints:public` / `endpoints:external-redirect` |
| 8. `process` 插件响应返回 `Set-Cookie` | 禁止；宿主会直接返回 `502` |
| 9. `process` 插件收到 `is_strm: true` 的 `transfer.completed` 仍继续上传 | 必须直接忽略并返回 `200`/`202`，否则循环触发 |
| 10. Vite MF `shared` 漏写 `import: false` 或把 React 打进包 | 5 个共享依赖必须全写 `singleton: true, import: false` |
| 11. 把 `standalone-theme.css` 导入组件或 `style.css` | 只能从 `standalone-main.tsx` 导入，避免污染宿主主题 |
| 12. 忘更新 `scripts/build-all.mjs`、`ci.yml` 或残留旧版 `dist/*.cmplugin` | 同步 `WASM_CRATE_TARGET_MAP`、`ci.yml`，递增版本并跑 `build-all.mjs` 自动清理旧包 |

---

## 8. 交付前机器可验证清单

```sh
# 1. Rust clippy (-D warnings) 与测试（改动涉及的每个 crate）
cargo clippy --manifest-path <crate>/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path <crate>/Cargo.toml

# 2. 行数硬限制（生产 .rs <= 800 行）
git ls-files '*.rs' | xargs wc -l | awk '$2=="total"{next} $1>800{print "PROD>800:",$0}'

# 3. 前端类型检查与脚本测试
pnpm test
pnpm exec tsc --noEmit -p <plugin>/ui/tsconfig.json

# 4. 打包、产物与索引校验（确认无 standalone-theme.css 泄漏进 ui/assets/style.css）
CM_PLUGIN_CLI=/path/to/crawler-media node scripts/build-all.mjs
node scripts/verify-dist.mjs --require-dist
```

全部通过且 `git status` 无意外文件（无残留旧 `.cmplugin`、无临时调试数据）后即可交付。
