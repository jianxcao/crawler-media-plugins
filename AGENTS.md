# AGENTS.md

本仓库（`crawler-media-plugins`）coding agent（Codex / Claude Code / Cursor / Antigravity）的首要指令。开发或生成新插件时请同时阅读 [`docs/ai-plugin-guide.md`](docs/ai-plugin-guide.md)。

## 仓库概览

托管 [crawler-media](https://github.com/jianxcao/crawler-media) 的官方插件，支持双运行时 `.cmplugin`：
- **WASM 沙箱插件**（默认，`runtime = "wasm"`）：Rust `wasm32-wasip2` Component，遵循 [`wit/`](wit/) 中的 `crawler:plugin@1.0.0` 契约。
- **托管子进程插件**（`runtime = "process"`）：纯 Rust 静态二进制 + [`packages/crawler-process-plugin-sdk`](packages/crawler-process-plugin-sdk)，经单向 UDS（`/tmp/cm-psock/<hash12>.sock`）通信。
- **前端微组件**：React 19 + Vite Module Federation，复用宿主提供的 `@crawler-media/plugin-ui-sdk` 与 `@crawler-media/plugin-ui-kit`。

### 目录与 Crate 地图

| 路径 | 职责 |
|---|---|
| `wit/` | 与宿主同步的 WIT 契约（`types.wit`、`services.wit`、`worlds.wit`） |
| `packages/crawler-process-plugin-sdk/` | 纯 Rust 托管子进程 SDK（`env`、`protocol`、`extractors`、`actions`、`server`） |
| `packages/plugin-ui-sdk/` | `@crawler-media/plugin-ui-sdk`（`PluginHostSDK`、`contracts.ts`、React Hooks） |
| `packages/plugin-ui-kit/` | `@crawler-media/plugin-ui-kit`（与宿主双主题对齐的基础 UI 组件） |
| `plugins/checkin/` | `cm.checkin` — WASM `task-plugin` + UI |
| `plugins/boost/` | `cm.boost` — WASM `task-plugin` + `hook-plugin` + UI |
| `plugins/site-statistic/` | `cm.site-statistic` — WASM `task-plugin` + `endpoint-plugin` + UI |
| `plugins/subscribe-reminder/` | `cm.subscribe-reminder` — WASM `task-plugin` + `endpoint-plugin` + UI |
| `plugins/pan115/` | `cm.pan115` — `runtime = "process"` 纯 Rust 子进程 + 独立 SQLite + UI + 独立调试模式 |
| `scripts/` | `manifest.mjs`、`build-all.mjs`、`verify-dist.mjs` 及单测 |
| `dist/` & `registry/index.json` | 已打包 `.cmplugin` 与官方市场索引（HTTPS + SHA-256） |
| `docs/` | 人类开发文档与面向 AI 的权威契约指南 |

### 9 个 Rust Crate（独立 workspace，各自带 `Cargo.lock`）
- `packages/crawler-process-plugin-sdk/Cargo.toml`
- `plugins/checkin/wasm/Cargo.toml`
- `plugins/boost/wasm-task/Cargo.toml`
- `plugins/boost/wasm-gate/Cargo.toml`
- `plugins/site-statistic/wasm-task/Cargo.toml`
- `plugins/site-statistic/wasm-api/Cargo.toml`
- `plugins/subscribe-reminder/wasm-task/Cargo.toml`
- `plugins/subscribe-reminder/wasm-api/Cargo.toml`
- `plugins/pan115/rust/Cargo.toml`

## 硬性规则

1. **零向后兼容 & 无密钥分发**：
   - 不写兼容层、垫片或旧字段兜底。
   - **禁止**引入插件签名/验签、公私钥、信任库、`.minisig` 或 `signature_url`；安全模型仅保留 **HTTPS + SHA-256 + 管理员按包授权（以及 `process` 插件的 `plugin-process-trust` 二次鉴权）**。
2. **宿主与网盘解耦**：
   - `runtime = "process"` 插件自行管理独立 SQLite（`CM_PLUGIN_DATA_DIR`）、凭据、目录缓存、上传队列与 `.strm` URL 前缀；宿主只认识通用文件、`replace_with_strm`、`library_refresh` 与流式 UDS 转发。
3. **Rust 规范**：
   - 生产 `.rs` 文件软 200 / 硬 800 行，生产函数软 60 / 硬 120 行。
   - 错误使用 `thiserror`；IO/解析路径禁止 `unwrap()` / `expect()`（测试除外）。
   - WASM 插件纯业务逻辑拆为不依赖 `wasm32` 的模块（如 `logic.rs`），以便在宿主机直接 `cargo test`；`wasm-task`/`wasm-api` 在非 `wasm32` 目标上的 `dlmalloc`/`wit-bindgen` unused 警告属正常现象。
   - 独立进程插件必须实现持久化 `ActionStore` 并使用 `serve`/`serve_with_shutdown` 处理 `SIGTERM`；严格按 `event_id` 幂等去重；不要在日志或错误消息中输出明文 Cookie / Token。
4. **Manifest 与 Schema 硬约束**：
   - 禁止在 `permissions` 中声明 `"config"`（`config`/`log`/`clock`/`runtime` 是隐式基础能力）。
   - `schemas/*.json` 顶层必须 `"type": "object"` 且 `"additionalProperties": false`；字段 `type` 必须是单一字符串，禁止数组联合类型（如 `["string", "null"]`）。
   - `runtime = "wasm"` 的端点禁止设置 `auth = "public"` 或 `allow_external_redirect = true`。
   - `cm.checkin` 中 `command:site.maintenance` 与 `command:site.check-in`、`command:site.verify-session` 并存是有意设计（支持父权限覆盖与细粒度授权），不要误删。
5. **前端 Module Federation 与主题隔离硬约束**：
   - `vite.config.mjs` 必须将 `react`、`react-dom`、`react/jsx-runtime`、`@crawler-media/plugin-ui-sdk`、`@crawler-media/plugin-ui-kit` 配置为 `{ singleton: true, import: false }`。
   - 禁止在 `ui/assets/` 产出 `.html` / `.map` 或泄漏 `createInvalidHookError` / `react-dom.production`。
   - 若包含独立调试模式（如 `plugins/pan115/ui/`），`standalone-theme.css` **只能**在 `standalone-main.tsx` 导入，严禁进入 `ui/assets/style.css`。
   - 使用宿主语义 CSS 变量（`--bg`、`--surface-*`、`--line`、`--text`、`--text-muted`、`--accent`、`--ok`、`--info`、`--warn`、`--danger`），避免硬编码单色主题。
6. **共享契约同步**：
   - `wit/`、`packages/plugin-ui-sdk/`、`packages/plugin-ui-kit/`、`packages/crawler-process-plugin-sdk/` 必须与相邻宿主仓库 `crawler-media` 保持一致；修改契约需先在宿主确认。
7. **Git 与产物纪律**：
   - 只在当前请求范围内改动；未获用户明确要求不 push `main`、不 force push、不开 PR。
   - 修改插件代码并准备发版时，递增 `plugin.toml` 的 `version`，重新运行 `build-all.mjs` 更新 `dist/*.cmplugin` 和 `registry/index.json`；不要残留旧版 `.cmplugin`。
   - 若新增插件或 UI，同步更新 `scripts/build-all.mjs`（WASM 需补 `WASM_CRATE_TARGET_MAP`）和 `.github/workflows/ci.yml`。

## 常用校验命令

```sh
# 1. Rust clippy (-D warnings) 与测试（全部 9 个 crate）
for m in \
  packages/crawler-process-plugin-sdk/Cargo.toml \
  plugins/checkin/wasm/Cargo.toml \
  plugins/boost/wasm-task/Cargo.toml \
  plugins/boost/wasm-gate/Cargo.toml \
  plugins/site-statistic/wasm-task/Cargo.toml \
  plugins/site-statistic/wasm-api/Cargo.toml \
  plugins/subscribe-reminder/wasm-task/Cargo.toml \
  plugins/subscribe-reminder/wasm-api/Cargo.toml \
  plugins/pan115/rust/Cargo.toml
do
  cargo clippy --manifest-path "$m" --all-targets -- -D warnings
  cargo test --manifest-path "$m"
done

# 2. JS/TS 测试与全量类型检查（全部 7 个 tsconfig）
pnpm test
for c in \
  packages/plugin-ui-sdk/tsconfig.json \
  packages/plugin-ui-kit/tsconfig.json \
  plugins/checkin/ui/tsconfig.json \
  plugins/boost/ui/tsconfig.json \
  plugins/site-statistic/ui/tsconfig.json \
  plugins/subscribe-reminder/ui/tsconfig.json \
  plugins/pan115/ui/tsconfig.json
do
  pnpm exec tsc --noEmit -p "$c"
done

# 3. 打包与完整性校验（局部重打可加 --ui-only / --skip-wasm / --skip-process）
CM_PLUGIN_CLI=/path/to/crawler-media node scripts/build-all.mjs
node scripts/verify-dist.mjs --require-dist

# 4. 生产 Rust 文件行数检查（硬上限 800 行）
git ls-files '*.rs' | xargs wc -l | awk '$2=="total"{next} $1>800{print "PROD>800:",$0}'
```

> 若在 `crawler-media` 宿主同机（Mac mini 资源紧张）并行执行 cargo 命令，请使用 `python3 ../crawler-media/scripts/with-build-lock.py` 包装并限制 `-j4` / `--test-threads=4`。
