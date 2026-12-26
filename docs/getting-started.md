# 快速上手：从零开发一个 crawler-media 插件

本指南带你从零创建一个最小可用的第三方插件，完成本地编译、校验、打包为 `.cmplugin`，并在本地 `crawler-media` 实例中上传安装与调试。

---

## 0. 选择运行时：`wasm` 还是 `process`？

在开始编写代码前，先确定插件后端的运行模式：

| 场景 | 推荐运行时 | 参考文档 |
|---|---|---|
| 定时任务、站点签到、刷流策略、数据统计、订阅提醒、Indexer、Hook 门控 | `runtime = "wasm"`（默认） | 本文下文 + [后端 WASM 与 WIT 契约指南](./backend-wasm.md) |
| 网盘上传/秒传/挂载、302 跳转与 Range 视频代理、大体积本地文件读写、独立 SQLite 库 | `runtime = "process"` | [托管子进程插件开发指南](./backend-process.md) |
| 交给 AI 编程助手（Codex / Claude / Cursor 等）从零生成或修改插件 | 两者皆可 | [AI 插件开发完整指南](./ai-plugin-guide.md) |

---

## 1. 环境准备

| 工具 | 要求 | 安装/检查命令 |
|---|---|---|
| Rust 工具链 | stable（edition 2024） | `rustc --version` |
| WASM 编译目标 | `wasm32-wasip2` | `rustup target add wasm32-wasip2` |
| Node.js | `>= 22`（仅含前端 UI 或运行校验脚本时需要） | `node -v` |
| pnpm | `>= 10`（开发前端 UI 时需要） | `pnpm -v` |
| `crawler-media` CLI | 主程序二进制（提供 `plugin validate` / `plugin pack`） | `crawler-media plugin --help` |

> 如果你只开发**纯后端插件**（例如定时任务、Hook、站点维护或通知渠道，不需要自定义前端界面），可以完全省略 `[ui]` 与 Node.js 步骤，宿主会自动根据 `schemas/config.schema.json` 渲染基础设置界面。

---

## 2. 最小插件目录骨架

一个标准第三方插件目录如下（以 `org.example.hello` 为例）：

```text
my-hello-plugin/
├── plugin.toml                   # 插件清单（必需）
├── schemas/
│   ├── config.schema.json        # 插件配置 JSON Schema（必需）
│   └── task.schema.json          # 任务入参 JSON Schema（声明 tasks 时必需）
├── components/
│   └── worker.wasm               # 编译好的 wasm32-wasip2 组件成品
├── wasm/                         # Rust 源码（不会打包进 .cmplugin）
│   ├── Cargo.toml
│   ├── src/lib.rs
│   └── wit/                      # 从本仓库根 wit/ 复制的 WIT 文件
└── ui/                           # 可选：自定义前端微组件
    ├── package.json
    ├── vite.config.mjs
    ├── src/
    ├── asset-manifest.json       # 构建生成（会打包进 .cmplugin）
    └── assets/                   # 构建生成（会打包进 .cmplugin）
```

> 打包时 `crawler-media plugin pack` 只会把 `plugin.toml`、`schemas/`、`components/*.wasm` 以及 `ui/asset-manifest.json` + `ui/assets/*` 打进 `.cmplugin` 归档，不会把 Rust/TS 源码和 `target/`、`node_modules/` 打进去。

---

## 3. 编写 `plugin.toml`

`plugin.toml` 是插件的唯一入口清单。以下是一个最小周期任务插件清单：

```toml
manifest_version = 1
id = "org.example.hello"          # 反向域名格式，全局唯一；官方插件保留 cm.* / builtin.* 前缀
name = "示例插件"
version = "0.1.0"                 # SemVer
api = "1.0.0"                     # 目标宿主插件 API 版本
license = "MIT"
authors = ["your-name"]
description = "每隔一小时读取配置并记录一条 KV 与日志的最小示例插件。"
config_schema = "schemas/config.schema.json"
state_schema = 1

[[components]]
id = "worker"
entry = "components/worker.wasm"
world = "crawler:plugin/task-plugin@1.0.0"
permissions = [
  "kv",
]

[[components.tasks]]
id = "ping"
input_schema = "schemas/task.schema.json"
concurrency_key = "ping"

[components.tasks.schedule]
kind = "interval"
seconds = 3600
```

### 容易踩坑的约束
- **不要在 `permissions` 中写 `"config"`**：读取自身配置（`config::get`）、写日志（`log::write`）、读时钟（`clock::now`）属于基础隐式能力，显式声明 `"config"` 权限会被校验器拒绝。
- **插件 ID 命名**：第三方插件建议使用反向域名（如 `org.yourname.myplugin`），避免使用官方保留的 `cm.*`、`builtin.*`。

---

## 4. 编写 JSON Schema

宿主会对配置与任务参数做严格校验，Schema 需满足：
1. 顶层 `"type": "object"`，且显式设置 `"additionalProperties": false`（不得为 `true`）。
2. 每个字段的 `"type"` 必须是**单一字符串类型**（例如 `"string"`、`"integer"`、`"boolean"`、`"array"`），不要使用联合数组类型（如 `["string", "null"]`）。

**`schemas/config.schema.json`**：

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "greeting": {
      "type": "string",
      "title": "问候语",
      "default": "hello"
    }
  }
}
```

**`schemas/task.schema.json`**：

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "note": {
      "type": "string",
      "title": "本次执行备注"
    }
  }
}
```

---

## 5. 编写并编译 WASM 组件

将本仓库根目录的 [`wit/`](../wit/) 复制到 `my-hello-plugin/wasm/wit/`，在 `wasm/Cargo.toml` 中配置 `cdylib` 与 `wit-bindgen`（完整模板见 [`plugins/checkin/wasm/Cargo.toml`](../plugins/checkin/wasm/Cargo.toml)），实现 `LifecycleGuest` 与 `TasksGuest` 两个 trait（详见 [后端 WASM 与 WIT 契约指南](./backend-wasm.md)）。

编译组件并复制成品到 `components/`：

```sh
cargo build --manifest-path my-hello-plugin/wasm/Cargo.toml \
  --target wasm32-wasip2 --release

mkdir -p my-hello-plugin/components
cp my-hello-plugin/wasm/target/wasm32-wasip2/release/my_hello_plugin.wasm \
  my-hello-plugin/components/worker.wasm
```

---

## 6. 校验与打包 `.cmplugin`

使用主程序的 CLI 子命令直接校验源码目录、打包归档并校验成品：

```sh
# 1. 校验插件目录（manifest、schema、wasm 组件导出与权限）
crawler-media plugin validate ./my-hello-plugin

# 2. 打包为 .cmplugin 归档
crawler-media plugin pack ./my-hello-plugin --output ./org.example.hello-0.1.0.cmplugin

# 3. 校验归档完整性与 SHA-256
crawler-media plugin validate ./org.example.hello-0.1.0.cmplugin
```

---

## 7. 在本地 `crawler-media` 中安装与调试

1. 启动本地 `crawler-media` 服务（默认前端 `http://127.0.0.1:3334`，后端 `http://127.0.0.1:18765`）。
2. 以管理员账号登录，进入 **「设置 -> 插件」**，点击 **「上传安装包」**，选择刚刚生成的 `org.example.hello-0.1.0.cmplugin`。
3. 核对宿主展示的权限列表并确认安装，然后点击 **「启用」**。
4. 进入该插件详情页：
   - 修改并保存插件配置（触发 `lifecycle.validate`）；
   - 在周期任务栏开启定时调度或点击 **「立即运行」**（触发 `tasks.run`）；
   - 打开 **「活动 -> 定时任务」** 可看到以插件名称显示的周期任务卡片。
5. 查看宿主后端日志（本地测试环境默认为 `~/Downloads/crawler-media/log/backend.log`），即可实时看到插件通过 `log::write` 输出的结构化日志。

### 迭代调试小贴士
- **纯业务逻辑用宿主机 Rust 单测**：像 [`plugins/checkin/wasm/src/logic.rs`](../plugins/checkin/wasm/src/logic.rs) 和 [`plugins/boost/wasm-task/src/`](../plugins/boost/wasm-task/src/) 一样，把纯业务判断拆成不依赖 `wasm32` 的模块，直接 `cargo test` 跑毫秒级单测，只有边界适配层放 `#[cfg(target_arch = "wasm32")]`。
- **升级覆盖测试**：修改代码后把 `plugin.toml` 的 `version` 递增（例如 `0.1.0` -> `0.1.1`），重新 `pack` 并在插件页上传升级即可测试无缝热切换。

---

## 下一步

- 深入学习所有 WIT World、宿主接口与权限控制：[后端 WASM 与 WIT 契约指南](./backend-wasm.md)
- 开发独立静态子进程插件（网盘上传、302/Range 代理、独立 SQLite）：[托管子进程插件开发指南](./backend-process.md)
- 为插件添加自定义 React 19 设置页、工作台和仪表盘卡片：[前端微组件（UI）开发指南](./frontend-ui.md)
- 使用 AI 编程助手开发插件时的权威速查手册：[AI 插件开发完整指南](./ai-plugin-guide.md)
- 自建第三方插件市场或向官方库提交插件：[打包、校验与第三方仓库发布](./publishing.md)
