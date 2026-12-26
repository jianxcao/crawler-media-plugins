# crawler-media 官方插件库 (Official Plugins)

本仓库托管 [crawler-media](https://github.com/jianxcao/crawler-media) 的官方独立扩展插件。宿主支持双运行时 `.cmplugin`：**WebAssembly (`wasm32-wasip2` Component Model) 后端沙箱** 与 **托管独立子进程 (`runtime = "process"` over UDS)**，前端均采用 React 19 Module Federation 微组件，并通过统一 `registry/index.json`（可选 `platforms` 多架构索引）对外提供在线市场发现与一键安装/升级。

## 插件清单

| 插件 ID | 版本 | 能力说明 |
|---|---|---|
| `cm.checkin` | `1.0.3` | **站点自动签到**：负责每日自动遍历已启用 PT 站点执行签到维护与会话状态校验，在插件工作台和站点面板展示最近运行摘要与签到回执（宿主不再内置非插件定时签到任务）。配合主机内置的 `builtin.nexusphp-maintenance` / CDP 浏览器引擎完成 HTTP 与浏览器签到。 |
| `cm.boost` | `1.0.1` | **自动刷流**：支持剧集/电影/动漫/纪录片/音乐分类筛选、免费/2x免费/非HR/做种数/吸血数/体积/发布时间/正则/时段/站点分享率目标过滤、磁盘空间保护、总配额硬上限与低水位动态淘汰（H&R/保种期/媒体库硬链/传输中/同文件多站保底保护）、免费到期保护（仅中断未完成下载）与做种条件删除、多站点独立规则覆盖以及全局配额订阅门禁。 |
| `cm.site-statistic` | `1.0.0` | **站点流量统计**：定时记录各 PT 站点（含 NexusPHP 与 M-Team）每日上传/下载/分享率/魔力值/做种数/做种体积/用户名/等级快照，支持独立上传/下载增量计算（7 天回溯）、PB 级 3 位小数舍入 `≈` 提示、近 7 日趋势图、饼图仪表盘与变更去重通知。 |
| `cm.subscribe-reminder` | `1.0.0` | **每日订阅更新提醒**：通过宿主订阅与 Catalog 能力定时检查订阅电视剧集和电影的播映/上映日期，按每批 8 条推送当天更新通知，并在追剧日历与仪表盘中展示今日更新及未来数日排期（无需插件内配置 API Key）。 |
| `cm.pan115` | `1.0.0` | **115 网盘 STRM（托管子进程）**：纯 Rust 独立进程插件，兼容 Cookie 与 Open API 双通道统一驱动、纯 Rust `ec115`/`m115`/OSS 上传与秒传、302 直链/Range 流式代理、自动上传后原地转 `.strm`、目录浏览与批量 `.strm` 生成、每日积分签到及生活事件增量同步。 |

## 文档与第三方插件开发

想了解本仓库目录结构，或从零开发/发布你自己的 `.cmplugin` 插件，请阅读 [`docs/`](docs/README.md)：

- **[仓库结构与文档导航](docs/README.md)** — `wit/`、`packages/`、`plugins/`、`scripts/`、`registry/` 职责总览与整体架构
- **[快速上手（从零开发插件）](docs/getting-started.md)** — 环境准备、最小插件目录骨架、`plugin.toml` / Schema、本地打包与宿主调试
- **[后端 WASM 与 WIT 契约指南](docs/backend-wasm.md)** — 7 种 WIT World、权限模型、Rust `wasm32-wasip2` 组件模板与最佳实践
- **[托管子进程插件开发指南](docs/backend-process.md)** — `runtime = "process"`、纯 Rust SDK、`UDS` 代理、公开 302 路由、事件与 Action 闭环
- **[前端微组件（UI）开发指南](docs/frontend-ui.md)** — React 19 Module Federation、`@crawler-media/plugin-ui-sdk` / `plugin-ui-kit` 用法与 Vite 约束
- **[打包、校验与第三方仓库发布](docs/publishing.md)** — 全量自检命令、自托管第三方插件市场源（`registry/index.json`）与 PR 清单
- **[AI 编程助手规范（AGENTS.md）](AGENTS.md)** — 本仓库硬性规范、目录地图、构建校验命令与开发约束（供 Codex / Claude / Cursor / Antigravity 自动加载）
- **[AI 插件开发完整指南](docs/ai-plugin-guide.md)** — 面向 AI 辅助从零生成 WASM / 托管子进程插件的单文件权威契约、模板、避坑清单与验收命令

## 在线仓库地址（Market）

- Raw Registry Index: `https://raw.githubusercontent.com/jianxcao/crawler-media-plugins/main/registry/index.json`

`crawler-media` 默认内置 `official` HTTPS 仓库源，在线安装/升级时直接通过 **HTTPS 传输 + `registry/index.json` 中的包体 SHA-256 摘要校验 + 管理员显式权限确认** 保证完整性与安全，无需配置或维护额外的签名公钥/私钥。管理员可在「设置 -> 插件 -> 插件市场」中直接浏览、安装和升级，也可从本仓库 `dist/` 下载 `.cmplugin` 归档离线上传安装。

## 本地构建与验证

需要 Rust `wasm32-wasip2` target、Node.js `>= 22`、`pnpm` 以及 `crawler-media` CLI binary（通过 `CM_PLUGIN_CLI` 指定，或自动在相邻目录寻找 `../crawler-media/target/{debug,release}/crawler-media`）。

```sh
pnpm install --frozen-lockfile
CM_PLUGIN_CLI=/path/to/crawler-media node scripts/build-all.mjs
```

验证测试、打包产物与索引一致性：

```sh
pnpm test
node scripts/verify-dist.mjs --require-dist
```
