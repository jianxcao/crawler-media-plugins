# 后端 WASM 与 WIT 契约开发指南

`crawler-media` 使用 **Wasmtime Component Model**（`wasm32-wasip2`）运行插件后端逻辑。插件与宿主之间完全通过 [`wit/`](../wit/) 目录中定义的 `crawler:plugin@1.0.0` WIT 契约通信。

---

## 1. 支持的 7 种 WIT World

在 `plugin.toml` 的 `[[components]]` 中，每个组件必须指定 `world` 字段。所有 World 定义见 [`wit/worlds.wit`](../wit/worlds.wit)：

| World 名称 | 必须导出的接口 | 额外导入的宿主能力 | 典型用途 |
|---|---|---|---|
| `crawler:plugin/task-plugin@1.0.0` | `lifecycle`, `tasks` | `http`, `commands`, `boost`, `indexer-cache` | 周期/手动任务（如 `cm.checkin`、`cm.boost` 调度组件） |
| `crawler:plugin/hook-plugin@1.0.0` | `lifecycle`, `hooks` | `http`, `notify`, `boost` | 下载前门控（`download.before`）、过滤补丁、事件通知 |
| `crawler:plugin/indexer-plugin@1.0.0` | `lifecycle`, `indexer` | `http`, `browser` | 自定义 PT 站点索引/搜索/RSS 适配器 |
| `crawler:plugin/maintenance-plugin@1.0.0` | `lifecycle`, `maintenance` | `http`, `browser` | 自定义站点会话校验（`verify-session`）与签到（`check-in`）引擎 |
| `crawler:plugin/endpoint-plugin@1.0.0` | `lifecycle`, `endpoints` | `http`, `commands`, `boost`, `indexer-cache` | 为插件暴露受控 HTTP 端点 |
| `crawler:plugin/list-plugin@1.0.0` | `lifecycle`, `lists` | `http` | 外部片单/榜单抓取源 |
| `crawler:plugin/channel-plugin@1.0.0` | `lifecycle`, `channels` | `http` | 自定义通知渠道投递（Telegram / Webhook / 企业微信等） |

> 一个插件可以包含**多个组件**，各自使用不同的 World。例如 [`plugins/boost/plugin.toml`](../plugins/boost/plugin.toml) 同时声明了：
> - `cycle`（`task-plugin`）：周期刷流选种与空间淘汰
> - `gate`（`hook-plugin`）：在 `download.before` 钩子中检查全局刷流配额

### 所有 World 共享的基础导入
每个 World 都自动 `include base` 和 `include reads`：
- `base`（无需声明权限即可使用）：`runtime`（上下文与取消信号）、`clock`（Unix 时间戳）、`config`（读取本插件配置）、`log`（结构化日志）。
- `reads`（需声明对应权限）：`kv`、`blob`、`site`、`subscribe`、`library`、`download`、`history`、`catalog`、`operations`。

---

## 2. 权限声明规则

在 `[[components]].permissions` 中按最小权限原则声明组件用到的能力。所有受控调用在运行时都会经过宿主权限检查，未授权的调用会直接返回 `ErrorCode::PermissionDenied`。

| 权限字符串 | 对应宿主能力 |
|---|---|
| `kv` / `blob` | 读写本插件隔离命名空间下的 KV / Blob 存储（支持 `if-match` 乐观锁） |
| `endpoints` | 允许 `endpoint-plugin` 通过 `/api/v1/plugins/{id}/endpoints/*` 暴露受鉴权的 HTTP 端点（1 MiB 请求体上限，禁止外部 `Location`） |
| `http` / `http:site-auth` | 经宿主 `net-guard` SSRF 防护发起外网请求（禁止访问内网/回环/元数据地址） |
| `browser:search` / `browser:maintenance` | 借用宿主受控浏览器会话（CDP）执行页面解析或站点维护 |
| `read:sites` | 读取站点列表、详情与统计（不含明文 Cookie/密码） |
| `read:subscribes` / `read:library` / `read:downloads` / `read:history` / `read:boost` / `read:catalog` | 只读查询对应宿主领域数据 |
| `command:site.maintenance` | 站点维护父权限（授予后同时覆盖 `site.check-in` 与 `site.verify-session`） |
| `command:site.check-in` / `command:site.verify-session` | 细粒度签到 / 会话校验子权限（可与父权限并存，支持管理员按动作单独授权） |
| `command:notify.send` | 通过宿主已配置的通知渠道发送消息通知（如 `cm.site-statistic`、`cm.subscribe-reminder`） |
| `command:library.refresh` / `command:schedule.set` / `command:schedule.disable` | 触发媒体库刷新、调整或禁用本插件关联调度任务 |
| `command:boost.run` | 触发刷流周期命令 |
| `command:indexer.search` / `command:indexer.rss` | 委托宿主索引器执行搜索或 RSS 拉取 |
| `command:downloader.add` / `command:downloader.control` / `command:downloader.delete-task` / `command:downloader.prepare-cleanup` / `command:downloader.delete-files` | 通过宿主下载服务受控添加、暂停/恢复、安全删种与两阶段清理文件 |
| `hooks:<hook_id>` | 注册对应 Hook（例如 `hooks:download.before`） |

> **注意**：`config`、`log`、`clock`、`runtime` 为隐式基础能力，**切勿**在 `permissions` 数组中写入 `"config"`，否则会被校验器直接拒绝。

---

## 3. Rust `wasm32-wasip2` 组件模板

官方插件采用 `no_std + alloc + dlmalloc`（大幅减小 `.wasm` 体积，同时支持宿主机 `cargo test` 跑纯业务单测）。

### `Cargo.toml` 参考

```toml
[package]
name = "my-hello-plugin"
version = "0.1.0"
edition = "2024"
publish = false

[workspace] # 独立 workspace，避免被上层仓库 Cargo workspace 吞并

[lib]
crate-type = ["cdylib"]

[dependencies]
wit-bindgen = { version = "=0.63.0", default-features = false, features = ["macros", "realloc"] }
dlmalloc = { version = "=0.2.13", features = ["global"] }
serde = { version = "1", default-features = false, features = ["derive", "alloc"] }
serde_json = { version = "1", default-features = false, features = ["alloc"] }

[profile.release]
opt-level = "s"
lto = true
strip = "symbols"
```

### `src/lib.rs` 骨架（以 `task-plugin` 为例）

完整可运行代码可直接对照 [`plugins/checkin/wasm/src/lib.rs`](../plugins/checkin/wasm/src/lib.rs)：

```rust
#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

pub mod logic; // 纯业务逻辑，直接用 `cargo test` 在宿主机测试

#[cfg(target_arch = "wasm32")]
#[global_allocator]
static ALLOC: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

#[cfg(all(target_arch = "wasm32", not(test)))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    core::arch::wasm32::unreachable()
}

// `no_std` wasm32 下需提供 `memcmp` 与 `cabi_realloc`（可直接复用 plugins/checkin/wasm/src/lib.rs）

#[cfg(target_arch = "wasm32")]
mod guest {
    use alloc::{string::String, vec::Vec};

    #[allow(dead_code)]
    mod wit_bindings {
        wit_bindgen::generate!({
            path: "wit",
            world: "crawler:plugin/task-plugin@1.0.0",
            generate_all,
        });
    }

    use wit_bindings::crawler::plugin::{
        clock, config, kv, log,
        types::{ApiError, TaskInput, TaskOutcome},
    };
    use wit_bindings::exports::crawler::plugin::{
        lifecycle::{Guest as LifecycleGuest, HealthState},
        tasks::Guest as TasksGuest,
    };

    struct MyPlugin;

    impl LifecycleGuest for MyPlugin {
        fn validate(_config_schema: String, _state_schema: u32) -> Result<(), ApiError> {
            // 可在此验证配置字段之间的业务约束
            Ok(())
        }

        fn health() -> Result<HealthState, ApiError> {
            Ok(HealthState::Healthy)
        }
    }

    impl TasksGuest for MyPlugin {
        fn run(input: TaskInput) -> Result<TaskOutcome, ApiError> {
            let cfg = config::get()?;
            let now = clock::now();
            let _ = log::write(
                log::Level::Info,
                "ping task executed",
                &[
                    ("task_id".into(), input.task_id.clone()),
                    ("config_rev".into(), alloc::format!("{}", cfg.revision)),
                ],
            );
            let _ = kv::put("last_run_at", alloc::format!("{now}").as_bytes(), None);
            Ok(TaskOutcome {
                partial: false,
                progress: 100,
                operation_ids: Vec::new(),
                summary: "ok".into(),
            })
        }
    }

    wit_bindings::export!(MyPlugin with_types_in wit_bindings);
}
```

---

## 4. Hook、Endpoint、多组件协作与定时任务

### 4.1 `hook-plugin` 声明（`[[components.hooks]]`）
```toml
[[components]]
id = "gate"
entry = "components/boost_gate.wasm"
world = "crawler:plugin/hook-plugin@1.0.0"
permissions = ["hooks:download.before", "read:boost"]

[[components.hooks]]
id = "download.before"
priority = 100
```

### 4.2 `endpoint-plugin` 声明与 `task-plugin` 共享 KV
当插件需要向自身 UI 提供聚合接口或「立即刷新」动作时，常见模式是 **双组件共享同一插件 KV 命名空间**（如 `cm.site-statistic` 与 `cm.subscribe-reminder`）：
- `task-plugin` 组件定时采集/计算并写入 `kv`；
- `endpoint-plugin` 组件读取 `kv` 供 UI 快速展示，并支持 `POST /refresh` 实时重算。

```toml
[[components]]
id = "api"
entry = "components/site_statistic_api.wasm"
world = "crawler:plugin/endpoint-plugin@1.0.0"
permissions = ["endpoints", "kv", "read:sites", "command:notify.send"]

[[components.endpoints]]
id = "summary"
method = "GET"
path = "/summary"
auth = "admin"
input_schema = "schemas/empty.schema.json"
capabilities = ["read:sites"]
```

> **WASM Endpoint 限制**：`runtime = "wasm"` 的端点 `auth` 仅允许 `"admin"` 或 `"user"`，**禁止**声明 `auth = "public"` 或 `allow_external_redirect = true`，且请求体受 `1 MiB` 限制。需要公开 302 路由或大流量流式代理请改用 [`runtime = "process"`](./backend-process.md)。

### 4.3 关键扩展查询接口（[`wit/services.wit`](../wit/services.wit)）
- `site::stats-detail(handle, refresh)`：读取站点完整流量快照（`uploaded`/`downloaded`/`ratio`/`bonus`/`seeding`/`seeding-size`/`username`/`user-level`）；
- `subscribe::list-details(page)`：分页读取订阅明细（含 `tmdb-id`/`douban-id`/`season`/`episode-from`/`episode-to`/`tracking-state`）；
- `catalog::season-episodes(tmdb-id, season)` 与 `catalog::movie-release(tmdb-id)`：查询剧集播映日与电影上映日，无需插件内置任何 API Key。

### 4.4 定时任务与命令提交最佳实践

1. **周期任务声明**：在 `plugin.toml` 中通过 `[[components.tasks]]` 声明 `id`、`input_schema`、`concurrency_key` 和 `[components.tasks.schedule]`（`kind = "interval"`、`seconds = <秒数>`）。插件启用后宿主自动投影到调度系统，并在「活动 -> 定时任务」展示为插件名称（多任务插件展示为 `<插件名> · <task_id>`）。
2. **幂等键（Idempotency Key）**：调用 `commands::submit` 发起有副作用的操作（如站点签到、添加/删除下载任务）时，务必基于业务语义构造稳定的 `idempotency_key`（例如 `checkin:<site_id>:<utc_day>`），防止重试导致重复提交。参考 [`plugins/checkin/wasm/src/logic.rs`](../plugins/checkin/wasm/src/logic.rs)。
3. **响应取消信号**：长循环（如遍历多个站点或下载任务）中应定期检查 `runtime::cancelled()`，一旦返回 `true` 立即收尾退出，避免阻塞插件停用或升级。
4. **结构化日志与错误脱敏**：不要把站点 Cookie、API Key 或带凭据的完整 URL 打进日志或错误消息；优先通过 `log::write` 的 `fields` 传递站点 ID、任务 ID 等安全字段。

---

## 5. 官方参考实现

- **单组件周期任务插件**：[`plugins/checkin/`](../plugins/checkin/) — 演示 `site::list` 分页遍历、`commands::submit` 发起 `site.maintenance`、`kv::put` 持久化最近执行摘要。
- **多组件（任务 + 钩子）复杂插件**：[`plugins/boost/`](../plugins/boost/) — 演示 `boost::snapshot` 读取全局刷流快照、`download.before` 钩子门控决策、以及多站点规则覆盖配置解析。
- **多组件（任务 + Endpoint + 统计通知）**：[`plugins/site-statistic/`](../plugins/site-statistic/) — 演示 `site::stats_detail`、双组件共享 KV、`command:notify.send` 与趋势图 UI。
- **多组件（任务 + Endpoint + Catalog 排期）**：[`plugins/subscribe-reminder/`](../plugins/subscribe-reminder/) — 演示 `subscribe::list_details`、`catalog::season_episodes` / `movie_release` 与分批通知去重。
