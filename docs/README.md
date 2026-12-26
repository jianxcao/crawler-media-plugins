# crawler-media 插件开发文档

本目录面向希望理解本仓库结构、参考官方插件源码、或独立开发第三方 `.cmplugin` 插件的开发者。

## 文档导航

| 文档 | 适合场景 |
|---|---|
| [快速上手（从零开发插件）](./getting-started.md) | 搭建开发环境、创建最小可用插件、打包 `.cmplugin` 并在本地宿主调试 |
| [后端 WASM 与 WIT 契约指南](./backend-wasm.md) | 理解 `wasm32-wasip2` 沙箱、7 种 WIT World、权限模型、定时任务与 Hook 写法 |
| [托管子进程插件开发指南](./backend-process.md) | 使用 `runtime = "process"`、纯 Rust SDK、`UDS` 代理、公开 302 路由、事件与 Action 闭环 |
| [前端微组件（UI）开发指南](./frontend-ui.md) | 使用 React 19 Module Federation、`plugin-ui-sdk` 与 `plugin-ui-kit` 编写插件页面 |
| [打包、校验与第三方仓库发布](./publishing.md) | `build-all.mjs` / `verify-dist.mjs` 规范、自建插件市场源（`registry/index.json`）与 PR 清单 |
| [AI 编程助手规范（AGENTS.md）](../AGENTS.md) | 供 Codex / Claude / Cursor / Antigravity 自动加载的本仓库硬性规范、目录地图与全量命令 |
| [AI 插件开发完整指南](./ai-plugin-guide.md) | 面向 AI 辅助开发的单文件权威契约速查、清单模板、防幻觉避坑清单与验收标准 |

---

## 仓库目录结构

```text
crawler-media-plugins/
├── README.md                     # 仓库首页与插件总览
├── AGENTS.md                     # AI 编程助手规范（硬性规则、目录地图与构建校验命令）
├── docs/                         # 架构说明、开发者文档与 AI 插件开发指南（本目录）
│   ├── ai-plugin-guide.md        # 面向 AI 的 WASM / process 插件单文件权威开发指南
├── wit/                          # 宿主与插件共享的 WIT 接口契约 (crawler:plugin@1.0.0)
│   ├── types.wit                 # 公共数据类型（错误码、任务、事件、分页、命令、站点等）
│   ├── services.wit              # 宿主暴露给 WASM 插件的能力接口（kv/http/site/commands/boost/...）
│   └── worlds.wit                # 7 种组件 World 定义（task-plugin、hook-plugin、indexer-plugin 等）
├── packages/                     # 共享包（pnpm workspace + Rust process SDK）
│   ├── crawler-process-plugin-sdk/ # 纯 Rust 托管子进程插件 SDK（UDS/TCP、ActionHub、协议类型）
│   ├── plugin-ui-sdk/            # @crawler-media/plugin-ui-sdk：宿主 Query/Command/Catalog/Nav 契约与 React Hooks
│   └── plugin-ui-kit/            # @crawler-media/plugin-ui-kit：与宿主设计令牌对齐的基础 UI 组件
├── plugins/                      # 官方插件源码目录（每个子目录对应一个独立 .cmplugin）
│   ├── checkin/                  # cm.checkin — 站点自动签到（WASM task-plugin + 4 个 UI Surface）
│   │   ├── plugin.toml           # 插件清单（ID、版本、组件、权限、任务调度、UI 声明）
│   │   ├── schemas/              # config.schema.json / task.schema.json（宿主校验与表单约束）
│   │   ├── wasm/                 # Rust wasm32-wasip2 组件源码（独立 Cargo crate）
│   │   ├── components/           # 构建产出的 .wasm 成品（打包进 .cmplugin）
│   │   └── ui/                   # React 19 + Vite Module Federation 前端源码与 asset-manifest.json
│   ├── boost/                    # cm.boost — 自动刷流（双 WASM：task-plugin + hook-plugin + UI）
│   ├── site-statistic/           # cm.site-statistic — 站点统计（双 WASM：task-plugin + api-plugin + UI）
│   ├── subscribe-reminder/       # cm.subscribe-reminder — 订阅更新提醒（双 WASM：task-plugin + api-plugin + UI）
│   └── pan115/                   # cm.pan115 — 115 网盘 STRM（runtime = "process" 纯 Rust 进程 + UI）
├── scripts/                      # 构建、索引生成与完整性校验脚本
│   ├── manifest.mjs              # plugin.toml 解析、能力汇总与 JSON Schema 基础校验
│   ├── build-all.mjs             # 一键编译 WASM/UI、打包 dist/*.cmplugin 并生成 registry/index.json
│   ├── verify-dist.mjs           # 校验插件源码、UI 资产清单、dist 包体 SHA-256 与索引一致性
│   └── *.test.mjs                # 构建与配置单测（node --test）
├── dist/                         # 已发布的 .cmplugin 成品归档（与 registry/index.json 一一对应）
├── registry/
│   └── index.json                # 插件市场索引文件（HTTPS + SHA-256）
└── .github/workflows/ci.yml      # GitHub Actions 持续集成（WASM 单测/构建 + TS 校验 + dist 校验）
```

## 整体运行架构

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                           crawler-media 宿主进程                            │
│                                                                            │
│  ┌──────────────────────┐    WIT (Component Model)    ┌─────────────────┐  │
│  │  Wasmtime 沙箱运行时  │ ◄─────────────────────────► │ *.wasm          │  │
│  │  • 权限/配额/超时门禁 │   import: kv/http/site/...  │ WASM 插件后端    │  │
│  │  • SSRF 网络守卫      │   export: lifecycle + world │                 │  │
│  └──────────────────────┘                             └─────────────────┘  │
│                                                                            │
│  ┌──────────────────────┐  HTTP/1.1 over UDS (0600)   ┌─────────────────┐  │
│  │  Process Supervisor  │ ──────────────────────────► │ bin/*           │  │
│  │  + 流式反向代理网关   │  /tmp/cm-psock/<hash12>.sock│ 独立进程插件后端 │  │
│  │  • POST /events      │  GET /actions/stream + ack  │ (独立 SQLite)    │  │
│  │  • /endpoints/* &    │  /public/* (唯一免登录 302) │                 │  │
│  └──────────────────────┘                             └─────────────────┘  │
│                                                                            │
│  ┌──────────────────────┐  @crawler-media/plugin-ui-sdk ┌───────────────┐  │
│  │  宿主 React 19 前端   │ ◄───────────────────────────► │ remoteEntry.js│  │
│  │  • Module Federation │   host.query / commands / nav │ 插件前端       │  │
│  │  • 同源受控资源加载   │   config / tasks / endpoint   │               │  │
│  └──────────────────────┘                               └───────────────┘  │
└────────────────────────────────────────────────────────────────────────────┘
```

### 关键设计原则

1. **双运行时按需隔离**：
   - `runtime = "wasm"`（默认）：插件后端编译为 `wasm32-wasip2` Component，在 Wasmtime 零特权沙箱中运行，无文件系统、无宿主数据库直连、无任意网络访问；所有能力经 WIT 接口按权限调用。
   - `runtime = "process"`：托管独立静态子进程，严格继承宿主 `UID`/`GID`/附加组/`umask`，需管理员在详情页显式授予执行信任（`plugin-process-trust`）后才允许拉起；在 `CM_PLUGIN_DATA_DIR` 内维护完全独立的 SQLite 数据库，仅通过单向 UDS（`/tmp/cm-psock/<hash12>.sock`）与宿主通信。
2. **权限最小化与显式授权**：组件在 `plugin.toml` 中声明 `permissions`，UI 在 `[ui].capabilities` 中声明前端能力。管理员安装/升级插件时，宿主会展示权限清单并要求显式确认。
3. **声明式周期任务**：插件不能在运行时私自往宿主任务队列注入未声明的后台任务；周期任务必须在 `plugin.toml` 的 `[[components.tasks]]` 静态声明，由宿主统一投影到任务调度系统并受管理员启停控制。
4. **前端共享 React 运行时**：插件前端以 Module Federation 方式加载，必须复用宿主提供的 `react`、`react-dom`、`@crawler-media/plugin-ui-sdk` 与 `@crawler-media/plugin-ui-kit`，严禁把 React 运行时重复打进插件包。
5. **简洁的分发校验**：在线市场仓库通过 **HTTPS + `registry/index.json` 包体 SHA-256 摘要 + 管理员权限确认** 保证安全，无需维护复杂的签名公私钥体系。
