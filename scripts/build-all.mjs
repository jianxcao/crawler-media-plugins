import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import {
  collectManifestCapabilities,
  discoverPluginDirs,
  parsePluginManifestToml,
} from "./manifest.mjs";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, "..");

const CONTENT_TYPES = new Map([
  [".js", "application/javascript"],
  [".mjs", "application/javascript"],
  [".css", "text/css"],
  [".json", "application/json"],
  [".svg", "image/svg+xml"],
  [".png", "image/png"],
  [".woff2", "font/woff2"],
]);

const LEAKED_REACT_MARKERS = ["createInvalidHookError", "react-dom.production"];
const FORBIDDEN_BUILTIN_REMOTES = ["cmBuiltinCheckin", "cmBuiltinBoost"];

const WASM_CRATE_TARGET_MAP = new Map([
  ["cm-checkin-plugin", "components/checkin.wasm"],
  ["cm-boost-task", "components/boost_task.wasm"],
  ["cm-boost-gate", "components/boost_gate.wasm"],
  ["cm-site-statistic-task", "components/site_statistic_task.wasm"],
  ["cm-site-statistic-api", "components/site_statistic_api.wasm"],
  ["cm-subscribe-reminder-task", "components/subscribe_reminder_task.wasm"],
  ["cm-subscribe-reminder-api", "components/subscribe_reminder_api.wasm"],
]);

export function hostPlatformKey() {
  const osMap = { darwin: "darwin", linux: "linux" };
  const archMap = { arm64: "arm64", x64: "amd64" };
  const osName = osMap[process.platform];
  const archName = archMap[process.arch];
  if (!osName || !archName) {
    throw new Error(`Unsupported host platform for process plugin build: ${process.platform}-${process.arch}`);
  }
  return `${osName}-${archName}`;
}

export function updateProcessBinaryShaInToml(source, platform, sha256Hex) {
  const header = `[process.binaries.${platform}]`;
  const idx = source.indexOf(header);
  if (idx === -1) {
    throw new Error(`plugin.toml missing section ${header}`);
  }
  const afterHeader = source.slice(idx);
  const nextSectionMatch = afterHeader.slice(header.length).search(/\n\[/);
  const sectionEnd =
    nextSectionMatch === -1 ? source.length : idx + header.length + nextSectionMatch + 1;
  const section = source.slice(idx, sectionEnd);
  const updated = section.replace(/^sha256\s*=\s*"[^"]*"/m, `sha256 = "${sha256Hex}"`);
  if (updated === section && !section.includes(`sha256 = "${sha256Hex}"`)) {
    throw new Error(`plugin.toml section ${header} missing sha256 field`);
  }
  return `${source.slice(0, idx)}${updated}${source.slice(sectionEnd)}`;
}

function walkFiles(dir) {
  if (!fs.existsSync(dir)) return [];
  const results = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...walkFiles(full));
    } else if (entry.isFile()) {
      results.push(full);
    }
  }
  return results.sort((a, b) => a.localeCompare(b));
}

function sha256File(filePath) {
  const data = fs.readFileSync(filePath);
  const hash = crypto.createHash("sha256").update(data).digest("hex");
  return { hash, size: data.byteLength, data };
}

function runOrThrow(cmd, args, cwd, extraEnv = {}) {
  const res = spawnSync(cmd, args, {
    cwd,
    stdio: "inherit",
    env: { ...process.env, ...extraEnv },
  });
  if (res.error) throw res.error;
  if (res.status !== 0) {
    throw new Error(`Command failed (${res.status}): ${cmd} ${args.join(" ")}`);
  }
}

export function buildPluginUi(pluginDir, manifest, repoRoot = REPO_ROOT) {
  const uiDir = path.join(pluginDir, "ui");
  if (!fs.existsSync(path.join(uiDir, "vite.config.mjs"))) {
    return;
  }
  const viteBin = path.join(repoRoot, "node_modules/vite/bin/vite.js");
  if (!fs.existsSync(viteBin)) {
    throw new Error(`vite binary not found at ${viteBin}; run pnpm install first`);
  }

  const uiDistRoot = path.join(uiDir, "ui-dist");
  fs.rmSync(uiDistRoot, { recursive: true, force: true });
  runOrThrow(process.execPath, [viteBin, "build", "--config", "vite.config.mjs"], uiDir);

  const builtUiDir = path.join(uiDistRoot, "ui");
  const builtAssetsDir = path.join(builtUiDir, "assets");
  if (!fs.existsSync(builtAssetsDir)) {
    throw new Error(`Missing built UI assets directory: ${builtAssetsDir}`);
  }

  for (const file of walkFiles(builtUiDir)) {
    if (file.endsWith(".html") || file.endsWith(".map")) {
      fs.rmSync(file, { force: true });
    }
  }

  const allBuiltFiles = walkFiles(builtUiDir);
  for (const file of allBuiltFiles) {
    if (file.endsWith(".html") || file.endsWith(".map")) {
      throw new Error(`Forbidden UI artifact remains after cleanup: ${file}`);
    }
  }

  const builtAssets = walkFiles(builtAssetsDir);
  const remoteEntryPath = path.join(builtAssetsDir, "remoteEntry.js");
  if (!fs.existsSync(remoteEntryPath)) {
    throw new Error(`Missing remoteEntry.js in ${builtAssetsDir}`);
  }

  for (const file of builtAssets) {
    if (!file.endsWith(".js") && !file.endsWith(".mjs")) continue;
    const content = fs.readFileSync(file, "utf8");
    for (const marker of LEAKED_REACT_MARKERS) {
      if (content.includes(marker)) {
        throw new Error(`Leaked React runtime marker '${marker}' found in ${file}`);
      }
    }
    for (const forbidden of FORBIDDEN_BUILTIN_REMOTES) {
      if (content.includes(forbidden)) {
        throw new Error(`Forbidden builtin remote '${forbidden}' found in ${file}`);
      }
    }
  }

  const remoteName = manifest.ui?.remote_name;
  if (remoteName) {
    const remoteEntryContent = fs.readFileSync(remoteEntryPath, "utf8");
    if (!remoteEntryContent.includes(remoteName)) {
      throw new Error(`remoteEntry.js in ${pluginDir} does not reference remote_name '${remoteName}'`);
    }
  }

  const targetAssetsDir = path.join(uiDir, "assets");
  fs.rmSync(targetAssetsDir, { recursive: true, force: true });
  fs.mkdirSync(targetAssetsDir, { recursive: true });

  const manifestFiles = [];
  for (const srcFile of builtAssets) {
    const relFromAssets = path.relative(builtAssetsDir, srcFile).split(path.sep).join("/");
    const destFile = path.join(targetAssetsDir, relFromAssets);
    fs.mkdirSync(path.dirname(destFile), { recursive: true });
    fs.copyFileSync(srcFile, destFile);
    const { hash, size } = sha256File(destFile);
    const ext = path.extname(destFile).toLowerCase();
    manifestFiles.push({
      path: `ui/assets/${relFromAssets}`,
      sha256: hash,
      size,
      content_type: CONTENT_TYPES.get(ext) ?? "application/octet-stream",
    });
  }

  manifestFiles.sort((a, b) => a.path.localeCompare(b.path));
  const assetManifestPath = path.join(uiDir, "asset-manifest.json");
  fs.writeFileSync(
    assetManifestPath,
    `${JSON.stringify({ version: 1, files: manifestFiles }, null, 2)}\n`,
    "utf8",
  );
  console.log(
    `[ui] built ${manifest.id} (${manifest.ui?.remote_name ?? "-"}): ${manifestFiles.length} assets`,
  );
}

function buildPluginWasms(pluginDir) {
  const entries = fs.readdirSync(pluginDir, { withFileTypes: true });
  const cargoDirs = entries
    .filter((e) => e.isDirectory() && e.name.startsWith("wasm"))
    .map((e) => path.join(pluginDir, e.name))
    .filter((d) => fs.existsSync(path.join(d, "Cargo.toml")))
    .sort((a, b) => a.localeCompare(b));

  for (const crateDir of cargoDirs) {
    const cargoToml = fs.readFileSync(path.join(crateDir, "Cargo.toml"), "utf8");
    const nameMatch = cargoToml.match(/^name\s*=\s*"([^"]+)"/m);
    if (!nameMatch) {
      throw new Error(`Could not find package name in ${path.join(crateDir, "Cargo.toml")}`);
    }
    const pkgName = nameMatch[1];
    const targetRel = WASM_CRATE_TARGET_MAP.get(pkgName);
    if (!targetRel) {
      throw new Error(`Unknown WASM crate '${pkgName}' in ${crateDir}`);
    }

    runOrThrow(
      "cargo",
      ["build", "--manifest-path", path.join(crateDir, "Cargo.toml"), "--target", "wasm32-wasip2", "--release"],
      REPO_ROOT,
    );

    const wasmLibName = `${pkgName.replace(/-/g, "_")}.wasm`;
    const builtWasm = path.join(crateDir, "target/wasm32-wasip2/release", wasmLibName);
    if (!fs.existsSync(builtWasm)) {
      throw new Error(`Built WASM component not found at ${builtWasm}`);
    }
    const destWasm = path.join(pluginDir, targetRel);
    fs.mkdirSync(path.dirname(destWasm), { recursive: true });
    fs.copyFileSync(builtWasm, destWasm);
    console.log(`[wasm] copied ${pkgName} -> ${path.relative(REPO_ROOT, destWasm)}`);
  }
}

function buildPluginProcessBinary(pluginDir, manifest) {
  const rustDir = path.join(pluginDir, "rust");
  const cargoTomlPath = path.join(rustDir, "Cargo.toml");
  if (!fs.existsSync(cargoTomlPath)) {
    return manifest;
  }
  const platform = hostPlatformKey();
  const binSpec = manifest.process?.binaries?.[platform];
  if (!binSpec?.path) {
    console.log(`[process] skipping ${manifest.id}: no [process.binaries.${platform}] entry`);
    return manifest;
  }
  const cargoToml = fs.readFileSync(cargoTomlPath, "utf8");
  const nameMatch = cargoToml.match(/^name\s*=\s*"([^"]+)"/m);
  if (!nameMatch) {
    throw new Error(`Could not find package name in ${cargoTomlPath}`);
  }
  const binName = nameMatch[1];
  runOrThrow("cargo", ["build", "-j4", "--manifest-path", cargoTomlPath, "--release"], REPO_ROOT);
  const builtBin = path.join(rustDir, "target/release", binName);
  if (!fs.existsSync(builtBin)) {
    throw new Error(`Built process plugin binary not found at ${builtBin}`);
  }
  const destBin = path.join(pluginDir, binSpec.path);
  fs.mkdirSync(path.dirname(destBin), { recursive: true });
  fs.copyFileSync(builtBin, destBin);
  fs.chmodSync(destBin, 0o755);
  const { hash } = sha256File(destBin);
  const manifestPath = path.join(pluginDir, "plugin.toml");
  const rawToml = fs.readFileSync(manifestPath, "utf8");
  const updatedToml = updateProcessBinaryShaInToml(rawToml, platform, hash);
  fs.writeFileSync(manifestPath, updatedToml, "utf8");
  console.log(`[process] built ${manifest.id} (${platform}) -> ${path.relative(REPO_ROOT, destBin)} (${hash.slice(0, 12)}...)`);
  return parsePluginManifestToml(updatedToml);
}

function resolveCrawlerMediaBin() {
  for (const envName of ["CM_PLUGIN_CLI", "CRAWLER_MEDIA_BIN"]) {
    const val = process.env[envName];
    if (val && fs.existsSync(val)) {
      return val;
    }
  }
  const whichRes = spawnSync("which", ["crawler-media"], { encoding: "utf8" });
  if (whichRes.status === 0 && whichRes.stdout.trim()) {
    return whichRes.stdout.trim();
  }
  const siblingCandidates = [
    path.resolve(REPO_ROOT, "../crawler-media/target/debug/crawler-media"),
    path.resolve(REPO_ROOT, "../crawler-media/target/release/crawler-media"),
  ];
  for (const candidate of siblingCandidates) {
    if (fs.existsSync(candidate)) return candidate;
  }
  throw new Error(
    "crawler-media binary not found. Set CM_PLUGIN_CLI / CRAWLER_MEDIA_BIN or install crawler-media in PATH.",
  );
}

export function buildIndexEntry(manifest, sha256, releaseBaseUrl, pluginSlug) {
  const pkgFile = `${manifest.id}-${manifest.version}.cmplugin`;
  const baseUrl = (
    releaseBaseUrl ||
    process.env.CM_RELEASE_BASE_URL ||
    "https://raw.githubusercontent.com/jianxcao/crawler-media-plugins/main/dist"
  ).replace(/\/+$/, "");

  const entry = {
    id: manifest.id,
    name: manifest.name,
    version: manifest.version,
    description: manifest.description,
    authors: manifest.authors ?? [],
    license: manifest.license ?? "MIT",
    package_url: `${baseUrl}/${pkgFile}`,
    sha256,
    capabilities: collectManifestCapabilities(manifest),
    homepage:
      manifest.homepage ??
      `https://github.com/jianxcao/crawler-media-plugins/tree/main/plugins/${pluginSlug ?? manifest.id.replace(/^cm\./, "")}`,
  };

  if (manifest.runtime === "process") {
    entry.runtime = "process";
    const binaries = manifest.process?.binaries ?? {};
    const platforms = {};
    for (const [plat, spec] of Object.entries(binaries)) {
      if (spec?.path) {
        platforms[plat] = {
          package_url: `${baseUrl}/${pkgFile}`,
          sha256,
        };
      }
    }
    entry.platforms = platforms;
  }

  return entry;
}

export function cleanStaleDistArtifacts(distDir, pluginId) {
  if (!fs.existsSync(distDir)) return [];
  const prefix = `${pluginId}-`;
  const removed = [];
  for (const entry of fs.readdirSync(distDir, { withFileTypes: true })) {
    if (!entry.isFile()) continue;
    const name = entry.name;
    if (!name.startsWith(prefix)) continue;
    let versionPart = null;
    if (name.endsWith(".cmplugin.minisig")) {
      versionPart = name.slice(prefix.length, -".cmplugin.minisig".length);
    } else if (name.endsWith(".cmplugin")) {
      versionPart = name.slice(prefix.length, -".cmplugin".length);
    }
    if (versionPart && /^\d/.test(versionPart)) {
      fs.rmSync(path.join(distDir, name), { force: true });
      removed.push(name);
    }
  }
  return removed.sort((a, b) => a.localeCompare(b));
}

function main() {
  const args = new Set(process.argv.slice(2));
  const uiOnly = args.has("--ui-only");
  const verifyOnly = args.has("--verify-only");
  const skipWasm = args.has("--skip-wasm");
  const skipProcess = args.has("--skip-process");

  if (verifyOnly) {
    runOrThrow(process.execPath, [path.join(__dirname, "verify-dist.mjs")], REPO_ROOT);
    return;
  }

  const pluginDirs = discoverPluginDirs(REPO_ROOT);
  if (pluginDirs.length === 0) {
    throw new Error(`No plugins found under ${path.join(REPO_ROOT, "plugins")}`);
  }

  if (uiOnly) {
    for (const dir of pluginDirs) {
      const manifest = parsePluginManifestToml(
        fs.readFileSync(path.join(dir, "plugin.toml"), "utf8"),
      );
      buildPluginUi(dir, manifest);
    }
    return;
  }

  const crawlerBin = resolveCrawlerMediaBin();
  const distDir = path.join(REPO_ROOT, "dist");
  const registryDir = path.join(REPO_ROOT, "registry");
  fs.mkdirSync(distDir, { recursive: true });
  fs.mkdirSync(registryDir, { recursive: true });

  const indexPlugins = [];
  for (const dir of pluginDirs) {
    let manifest = parsePluginManifestToml(
      fs.readFileSync(path.join(dir, "plugin.toml"), "utf8"),
    );
    if (manifest.runtime === "process") {
      if (!skipProcess) {
        manifest = buildPluginProcessBinary(dir, manifest);
      }
    } else if (!skipWasm) {
      buildPluginWasms(dir);
    }
    buildPluginUi(dir, manifest);

    runOrThrow(crawlerBin, ["plugin", "validate", dir], REPO_ROOT);
    const outPkg = path.join(distDir, `${manifest.id}-${manifest.version}.cmplugin`);
    cleanStaleDistArtifacts(distDir, manifest.id);
    runOrThrow(crawlerBin, ["plugin", "pack", dir, "--output", outPkg], REPO_ROOT);
    runOrThrow(crawlerBin, ["plugin", "validate", outPkg], REPO_ROOT);

    const { hash } = sha256File(outPkg);
    indexPlugins.push(buildIndexEntry(manifest, hash, undefined, path.basename(dir)));
  }

  const indexPayload = {
    schema_version: 1,
    generated_at: new Date().toISOString(),
    repository: {
      id: "official",
      name: "crawler-media Official Plugins",
    },
    plugins: indexPlugins,
  };
  fs.writeFileSync(
    path.join(registryDir, "index.json"),
    `${JSON.stringify(indexPayload, null, 2)}\n`,
    "utf8",
  );
  console.log(`[registry] wrote registry/index.json (${indexPlugins.length} plugins)`);

  runOrThrow(
    process.execPath,
    [path.join(__dirname, "verify-dist.mjs"), "--require-dist"],
    REPO_ROOT,
  );
}

const isEntrypoint =
  process.argv[1] && path.resolve(process.argv[1]) === path.resolve(__filename);
if (isEntrypoint) {
  main();
}
