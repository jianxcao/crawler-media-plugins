# 前端微组件（UI）开发指南

如果插件需要自定义的设置表单、独立工作台页面或仪表盘卡片，可以通过 **React 19 + Vite Module Federation** 提供前端微组件，由 `crawler-media` 宿主前端同源安全加载。

---

## 1. 在 `plugin.toml` 中声明 `[ui]`

```toml
[ui]
kind = "federation-react"
contract = "1.0.0"
remote_name = "myHelloPlugin"     # 全局唯一的驼峰 remote 名称（勿与其它插件冲突）
entry = "ui/assets/remoteEntry.js"
asset_manifest = "ui/asset-manifest.json"
react = "19.3.0"
react_dom = "19.3.0"
capabilities = [
  "read:sites",
  "read:history",
  "task:run:ping",
]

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
title = "插件详情"
icon = "activity"

[[ui.surfaces]]
id = "app"
kind = "app"
expose = "./App"
title = "独立工作台"
icon = "gauge"

[[ui.surfaces]]
id = "dashboard"
kind = "dashboard"
expose = "./Dashboard"
title = "概览卡片"
icon = "check-circle"
```

### 4 种 Surface 的宿主挂载位置

| `kind` | 挂载位置 | 常见用途 |
|---|---|---|
| `config` | 「设置 -> 插件 -> `<插件>` -> 配置」页签 | 替代宿主默认 JSON 表单，提供更友好的站点/下载器选择与校验 |
| `page` | 「设置 -> 插件 -> `<插件>`」主内容页 | 插件运行状态、历史记录、快捷操作 |
| `app` | 宿主主导航「插件应用」独立路由 `/plugin-apps/<plugin_id>/app` | 完整工作台（如签到工作台、刷流工作台） |
| `dashboard` | 仪表盘 / 插件概览页 | 精简指标卡片与一键跳转 |

> 所有 4 种 Surface 都是可选的，按需声明即可；每个声明的 `expose` 必须与 `vite.config.mjs` 中 `federation({ exposes })` 的键严格一致。

---

## 2. 使用 `@crawler-media/plugin-ui-sdk`

每个暴露的 React 组件默认接收 `PluginSurfaceProps`（定义见 [`packages/plugin-ui-sdk/src/contracts.ts`](../packages/plugin-ui-sdk/src/contracts.ts)）：

```tsx
import "./style.css";
import type { PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { ActionBar, Card, FormField } from "@crawler-media/plugin-ui-kit";

export default function MyConfig({ host, config }: PluginSurfaceProps) {
  // host: PluginHostSDK 实例
  // config: 当前配置值与保存回调（仅 config surface 传入）
  ...
}
```

### `host`（`PluginHostSDK`）核心能力

插件前端**禁止**直接 `fetch` 宿主私有接口或绕过宿主读取浏览器存储，应统一调用 `host` SDK：

| API | 用途 | 所需 `capabilities` |
|---|---|---|
| `host.supports(cap)` | 运行时判断当前用户/插件是否具备某能力（用于按钮置灰或降级展示） | 无 |
| `host.environment.get()` | 获取当前主题、语言、布局与登录用户基础信息 | 无 |
| `host.catalogs.list("sites" \| "downloaders" \| ...)` | 拉取下拉选项列表（站点、下载器等） | 对应 `read:*` |
| `host.query(name, input)` / `usePluginQuery` | 执行宿主声明的受控只读查询（如签到回执、刷流快照） | 对应 `read:*` |
| `host.objects.resolve(kind, id, revision?)` | 解析领域对象为带防伪品牌的 `UiHandle` 与当前 `revision` | 对应 `read:*` |
| `host.commands.submit(kind, payload, { expectedRevision, idempotencyKey })` / `usePluginCommand` | 提交写操作命令并返回 `OperationRef` | 对应 `command:*` |
| `host.operations.get(id)` / `host.operations.watch(id, listener)` | 查询或订阅异步操作直到终态（`isTerminalOperation`） | 无 |
| `host.endpoint.request(path, { method, query, body, signal })` | 调用插件自身的后端 HTTP 端点（WASM `endpoint-plugin` 如 `/summary`、`/refresh`，或 `process` 插件的 `/admin/*` 接口） | 后端端点声明的 `auth` / `capabilities` |
| `host.tasks.list()` / `host.tasks.run(taskId, input, opts)` / `host.tasks.receipts(...)` | 查看、手动触发本插件声明的任务并读取回执 | `task:run:<task_id>` |
| `host.downloads.add(...)` / `host.downloads.cleanup(...)` | 经宿主下载器添加种子或两阶段安全清理插件归属任务/文件 | 对应下载命令权限 |
| `host.ui.toast(...)` / `host.ui.confirm(...)` / `host.ui.dialog(...)` | 调用宿主统一 Toast、确认弹窗与对话框容器 | 无 |
| `host.navigation.open(target, params)` | 跳转到宿主媒体库、影片详情、搜索页或本插件的其它 Surface | 无 |

`config` Surface 额外接收 `config?: PluginConfigController`（含 `values`、`schemaRevision`、`revision`、`editable`、`onDraftChange`、`save`），用于与宿主插件设置页的保存状态联动。

完整类型定义与 React Hooks（`usePluginQuery`、`usePluginCommand` 等）见：
- [`packages/plugin-ui-sdk/src/contracts.ts`](../packages/plugin-ui-sdk/src/contracts.ts)
- [`packages/plugin-ui-sdk/src/react.tsx`](../packages/plugin-ui-sdk/src/react.tsx)

示例：`host.endpoint.request` 在 [`plugins/pan115/ui/src/api.ts`](../plugins/pan115/ui/src/api.ts) 与 [`plugins/site-statistic/ui/src/shared.ts`](../plugins/site-statistic/ui/src/shared.ts) 中的用法：
```ts
const res = await host.endpoint.request("/admin/overview", { method: "GET" });
await host.endpoint.request("/refresh", { method: "POST", body: { notify: true } });
```

---

## 3. 使用 `@crawler-media/plugin-ui-kit` 与主题规范

为保持与宿主 **Silver Glass（深色） / Porcelain Paper（浅色）** 双主题一致的视觉风格，推荐优先使用 [`packages/plugin-ui-kit`](../packages/plugin-ui-kit/src/index.tsx) 提供的组件与宿主语义 CSS 变量：

- **布局与数据组件**：`PageHeader`、`Card`、`ActionBar`、`EmptyState`、`DataTable`、`StatBadge`、`StatusPill`、`FormField`
- **常用语义 CSS 变量**：`--bg`、`--surface-sidebar`、`--surface-main`、`--surface-raised`、`--surface-inset`、`--line`、`--line-strong`、`--text`、`--text-muted`、`--text-faint`、`--accent`、`--accent-soft`、`--glass-fill`、`--ok`、`--info`、`--warn`、`--danger`（避免硬编码浅色/深色背景色，确保切换主题自然融合）
- **交互组件对齐**：图标悬浮提示推荐使用 `@floating-ui/react`，大型云盘/文件列表虚拟滚动推荐使用 `@tanstack/react-virtual`（参考 [`plugins/pan115/ui/src/`](../plugins/pan115/ui/src/)）。

### 独立调试模式（Standalone）样式隔离

如果插件像 `cm.pan115` 一样支持脱离宿主独立调试（`standalone.html` + `standalone-main.tsx`）：
1. 独立预览用的主题变量表（如 `standalone-theme.css`）**只能**在 `standalone-main.tsx` 中导入；
2. 严禁在 `Config.tsx` / `Page.tsx` / `App.tsx` / `Dashboard.tsx` 或 `style.css` 中导入 `standalone-theme.css`，避免覆盖宿主自身主题；
3. 可在独立 `host` mock 中实现 `endpoint.request` 直接同源 `fetch` 后端（Vite dev server 代理），并让后端在 `/admin/overview` 等接口返回 `runtime_mode: "standalone" | "host"` 以解耦宿主专有 UI。

---

## 4. `vite.config.mjs` 与构建硬约束

请直接参照 [`plugins/checkin/ui/vite.config.mjs`](../plugins/checkin/ui/vite.config.mjs) 编写插件 UI 的 Vite 配置。以下是**必须遵守的 5 条硬约束**（`build-all.mjs` 与 `verify-dist.mjs` 会自动检查）：

1. **必须把 React 与 SDK 标为 `import: false` 的 singleton 共享依赖**：
   ```js
   shared: {
     react: { singleton: true, requiredVersion: "19.3.0", import: false },
     "react-dom": { singleton: true, requiredVersion: "19.3.0", import: false },
     "react/jsx-runtime": { singleton: true, requiredVersion: "19.3.0", import: false },
     "@crawler-media/plugin-ui-sdk": { singleton: true, requiredVersion: "1.0.0", import: false },
     "@crawler-media/plugin-ui-kit": { singleton: true, requiredVersion: "1.0.0", import: false },
   }
   ```
   如果产物 JS 中意外打进了 `react-dom.production` 或 `createInvalidHookError`，构建脚本会直接报错拦截，避免多份 React 实例崩溃。
2. **`base: "./"` 与单份 CSS**：`cssCodeSplit: false`，并通过 `assetFileNames` 输出固定的 `assets/style.css`，确保在宿主任意子路径挂载时相对资源路径有效。
3. **禁止输出 `.html` 和 `.map`**：设置 `sourcemap: false`，产物目录 `ui/assets/` 内不得残留任何 `.html` 或 `.map` 文件。
4. **必须维护 `ui/asset-manifest.json`**：列出 `ui/assets/` 下的全部文件及其 `sha256`、`size`、`content_type`。使用本仓库 `scripts/build-all.mjs` 构建时会自动生成并校验；不得有未声明的游离文件。
5. **`remote_name` 全局唯一**：`vite.config.mjs` 的 `federation({ name })` 必须与 `plugin.toml` 的 `[ui].remote_name` 完全一致，且不要使用保留名（如 `cmBuiltinCheckin`、`cmBuiltinBoost`）。

---

## 5. 官方参考实现

- 轻量级设置页与状态面板：[`plugins/checkin/ui/src/`](../plugins/checkin/ui/src/)
- 多规则复杂表单 + 数据表格 + 异步命令操作：[`plugins/boost/ui/src/`](../plugins/boost/ui/src/)
- 图表仪表盘 + `endpoint.request` 刷新：[`plugins/site-statistic/ui/src/`](../plugins/site-statistic/ui/src/)
- 追剧日历排期 + 分批状态展示：[`plugins/subscribe-reminder/ui/src/`](../plugins/subscribe-reminder/ui/src/)
- 双主题融合 + `@floating-ui/react` Tooltip + `@tanstack/react-virtual` 虚拟滚动 + 独立调试页：[`plugins/pan115/ui/src/`](../plugins/pan115/ui/src/)
