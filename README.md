# crawler-media 官方插件库 (Official Plugins)

本仓库托管 [crawler-media](https://github.com/jianxcao/crawler-media) 的官方独立扩展插件，采用 WebAssembly (`wasm32-wasip2` Component Model) 后端沙箱 + React 19 Module Federation 前端微组件打包为 `.cmplugin` 归档，并通过 `registry/index.json` 对外提供在线市场发现与一键安装/升级。

## 插件清单

| 插件 ID | 版本 | 能力说明 |
|---|---|---|
| `cm.checkin` | `1.0.3` | **站点自动签到**：负责每日自动遍历已启用 PT 站点执行签到维护与会话状态校验，在插件工作台和站点面板展示最近运行摘要与签到回执（宿主不再内置非插件定时签到任务）。配合主机内置的 `builtin.nexusphp-maintenance` / CDP 浏览器引擎完成 HTTP 与浏览器签到。 |
| `cm.boost` | `1.0.1` | **自动刷流**：支持剧集/电影/动漫/纪录片/音乐分类筛选、免费/2x免费/非HR/做种数/吸血数/体积/发布时间/正则/时段/站点分享率目标过滤、磁盘空间保护、总配额硬上限与低水位动态淘汰（H&R/保种期/媒体库硬链/传输中/同文件多站保底保护）、免费到期保护（仅中断未完成下载）与做种条件删除、多站点独立规则覆盖以及全局配额订阅门禁。 |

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
