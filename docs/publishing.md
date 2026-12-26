# 打包、校验与第三方插件源发布指南

本指南说明如何验证插件产物、托管你自己的第三方插件市场源，以及向本官方仓库提交 PR 的检查要求。

---

## 1. 本地全量构建与自检

在本仓库根目录下执行：

```sh
# 1. 安装前端依赖
pnpm install --frozen-lockfile

# 2. 跑全部 9 个 Rust crate 的 clippy（-D warnings）与单测
for manifest in \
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
  cargo clippy --manifest-path "$manifest" --all-targets -- -D warnings
  cargo test --manifest-path "$manifest"
done

# 3. 编译 WASM + 独立进程二进制 + 前端微组件 + 打包 dist/*.cmplugin + 重写 registry/index.json
CM_PLUGIN_CLI=/path/to/crawler-media node scripts/build-all.mjs

# 4. 跑脚本单测 + 全部 7 个 tsconfig 类型检查 + 产物完整性校验
pnpm test
for cfg in \
  packages/plugin-ui-sdk/tsconfig.json \
  packages/plugin-ui-kit/tsconfig.json \
  plugins/checkin/ui/tsconfig.json \
  plugins/boost/ui/tsconfig.json \
  plugins/site-statistic/ui/tsconfig.json \
  plugins/subscribe-reminder/ui/tsconfig.json \
  plugins/pan115/ui/tsconfig.json
do
  pnpm exec tsc --noEmit -p "$cfg"
done
node scripts/verify-dist.mjs --require-dist
```

### 常用局部构建参数
- `node scripts/build-all.mjs --ui-only`：仅重新编译所有插件前端微组件并刷新 `ui/asset-manifest.json`（不重新编译 WASM/进程二进制或打包 `.cmplugin`）。
- `node scripts/build-all.mjs --skip-wasm`：跳过 WASM `cargo build`，复用已有 `components/*.wasm`。
- `node scripts/build-all.mjs --skip-process`：跳过 `runtime = "process"` 的 Rust release 构建，复用已有 `bin/*`。
- `node scripts/build-all.mjs --verify-only`：仅执行 `verify-dist.mjs` 校验。

### `verify-dist.mjs` 强制校验项
- `plugin.toml` 合法、`manifest_version == 1`，组件未声明隐式 `config` 权限；
- `schemas/*.json` 合法，无联合数组类型、无 `additionalProperties: true`；
- WASM 插件：每个声明的 `.wasm` 存在且具备有效 `\0asm` 魔数；
- 独立进程插件：至少声明一个 `[process.binaries.<platform>]`，对应二进制存在且 `sha256` 精确匹配；`registry/index.json` 中必须包含 `runtime: "process"` 与合法 `platforms` 映射；
- `ui/assets/` 内无 `.html` / `.map`、无 React 运行时泄漏、无未在 `ui/asset-manifest.json` 登记的游离文件，且每个文件 SHA-256 精确匹配；
- `dist/` 下只有 `registry/index.json` 当前索引引用的最新 `.cmplugin` 归档（`build-all.mjs` 会自动清理旧版本产物），且 `sha256`、`capabilities` 与 manifest 完全一致。

---

## 2. 发布自己的第三方插件仓库源（Market Repository）

第三方开发者无需合并进官方仓库，只需把自己的 `.cmplugin` 与一个静态 `index.json` 托管在任意支持 **HTTPS** 的静态空间（如 GitHub 仓库 Raw、GitHub Pages、Cloudflare R2/Pages 等），即可在 `crawler-media` 的「插件市场」中一键安装与升级。

### 最小 `index.json` 格式

```json
{
  "schema_version": 1,
  "generated_at": "2026-12-16T12:00:00.000Z",
  "repository": {
    "id": "my-community-repo",
    "name": "My Community Plugins"
  },
  "plugins": [
    {
      "id": "org.example.hello",
      "name": "示例插件",
      "version": "0.1.0",
      "description": "一句话说明插件用途。",
      "authors": ["your-name"],
      "license": "MIT",
      "package_url": "https://raw.githubusercontent.com/<you>/<repo>/main/dist/org.example.hello-0.1.0.cmplugin",
      "sha256": "<64 位小写十六进制 SHA-256>",
      "capabilities": ["kv"],
      "homepage": "https://github.com/<you>/<repo>"
    },
    {
      "id": "org.example.pan",
      "name": "示例网盘插件（独立进程）",
      "version": "0.1.0",
      "runtime": "process",
      "description": "按宿主平台自动选择对应架构的 .cmplugin。",
      "authors": ["your-name"],
      "license": "MIT",
      "platforms": {
        "linux-amd64": {
          "package_url": "https://raw.githubusercontent.com/<you>/<repo>/main/dist/org.example.pan-0.1.0-linux-amd64.cmplugin",
          "sha256": "<64 位小写十六进制 SHA-256>"
        },
        "linux-arm64": {
          "package_url": "https://raw.githubusercontent.com/<you>/<repo>/main/dist/org.example.pan-0.1.0-linux-arm64.cmplugin",
          "sha256": "<64 位小写十六进制 SHA-256>"
        },
        "darwin-arm64": {
          "package_url": "https://raw.githubusercontent.com/<you>/<repo>/main/dist/org.example.pan-0.1.0-darwin-arm64.cmplugin",
          "sha256": "<64 位小写十六进制 SHA-256>"
        }
      },
      "capabilities": ["library:read", "events:transfer.completed", "command:library.replace-with-strm", "endpoints", "endpoints:public", "endpoints:external-redirect"],
      "homepage": "https://github.com/<you>/<repo>"
    }
  ]
}
```

### 字段与安全要求
- `schema_version` 固定为 `1`。
- `runtime` 可选，默认 `"wasm"`；托管子进程插件设为 `"process"`，单包大小上限 `64 MiB`（WASM 插件为 `16 MiB`）。
- WASM 或通用包提供顶层 `package_url` + `sha256`；多架构子进程包改为提供 `platforms`（键限 `linux-amd64` / `linux-arm64` / `darwin-arm64`），宿主自动按自身平台选包并检测 SemVer 更新。若宿主平台不在 `platforms` 内，市场页会标记为「当前平台暂不支持」。
- `package_url` 必须为公网可达的 **HTTPS** 链接（宿主通过 `net-guard` 禁止私有网段/回环地址）。
- `sha256` 必须与 `.cmplugin` 实际字节流的 SHA-256 一致，下载后不匹配会被宿主拒绝安装。
- `capabilities` 应汇总该插件所有组件 `permissions` 与 `[ui].capabilities`（去重）。
- 不需要提供任何签名密钥或 `.minisig` 文件；宿主通过 **HTTPS + SHA-256 + 管理员权限审核确认**（独立进程插件另需在详情页显式授予执行信任）保证安全。

### 在宿主中接入第三方源
1. 管理员登录 `crawler-media`，进入 **「设置 -> 插件 -> 插件市场」**。
2. 点击 **「管理插件仓库」**，新增仓库源：填入自定义 ID、展示名称以及你的 `https://.../index.json` 地址并启用。
3. 保存后刷新市场列表，即可像官方插件一样在线浏览、安装和升级；后续发新版本时只需更新 `.cmplugin`、递增 SemVer 版本号并更新 `index.json` 中的 `version` / `package_url` / `sha256`。

> 也可直接使用 `CM_RELEASE_BASE_URL=https://... node scripts/build-all.mjs` 替换索引中的包体下载基础 URL。

---

## 3. 向官方仓库提交 PR 检查清单

如果你希望把插件贡献或改动提交到本官方仓库，请先确认：

1. **新插件构建接入**：新增插件放在 `plugins/<slug>/` 下；若新增 WASM crate，在 [`scripts/build-all.mjs`](../scripts/build-all.mjs) 的 `WASM_CRATE_TARGET_MAP` 中补充目标映射；若新增 `runtime = "process"` 插件，源码放 `plugins/<slug>/rust/Cargo.toml` 并在 `plugin.toml` 声明 `[process.binaries.<platform>]`；同时在 [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) 中加入对应 `cargo clippy` / `cargo test` / `cargo build` / `tsc --noEmit`。
2. **版本号与产物同步**：改动插件源码后务必递增 `plugin.toml` 的 `version`，重新运行 `build-all.mjs` 更新 `dist/*.cmplugin` 和 `registry/index.json`，确保不残留旧版 `.cmplugin`。
3. **CI 全绿**：本地跑通 Rust 单测、`pnpm test`、`tsc --noEmit` 与 `node scripts/verify-dist.mjs --require-dist`。
4. **文档同步**：如新增插件或变更配置/权限/能力，请同步更新根 [`README.md`](../README.md) 与 [`docs/`](./README.md)。
