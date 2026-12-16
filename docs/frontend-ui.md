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
| `host.commands.submit(kind, payload, { idempotencyKey })` / `usePluginCommand` | 提交写操作命令并返回 `OperationRef`（支持异步轮询至 `isTerminalOperation`） | 对应 `command:*` |
| `host.tasks.list()` / `host.tasks.run(taskId, input, opts)` | 查看并手动触发本插件声明的任务 | `task:run:<task_id>` |
| `host.navigation.open(target, params)` | 跳转到宿主媒体库、影片详情、搜索页或本插件的其它 Surface | 无 |

完整类型定义与 React Hooks（`usePluginQuery`、`usePluginCommand` 等）见：
- [`packages/plugin-ui-sdk/src/contracts.ts`](../packages/plugin-ui-sdk/src/contracts.ts)
- [`packages/plugin-ui-sdk/src/react.tsx`](../packages/plugin-ui-sdk/src/react.tsx)

---

## 3. 使用 `@crawler-media/plugin-ui-kit`

为保持与宿主银玻璃 / Netflix 主题一致的视觉风格，推荐优先使用 [`packages/plugin-ui-kit`](../packages/plugin-ui-kit/src/index.tsx) 提供的组件与 CSS 变量：

- **布局**：`PageHeader`、`Card`、`ActionBar`、`EmptyState`
- **数据展示**：`DataTable`、`StatBadge`、`StatusPill`
- **表单**：`FormField`

样式上可直接复用宿主注入的 CSS 变量（如 `var(--text)`、`var(--text-muted)`、`var(--ok)`、`var(--warn)`、`var(--danger)`），避免硬编码浅色/深色背景导致主题不协调。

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
