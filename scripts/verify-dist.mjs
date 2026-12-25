import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import {
  collectManifestCapabilities,
  discoverPluginDirs,
  parsePluginManifestToml,
  validateJsonSchemaBasics,
} from "./manifest.mjs";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, "..");

const LEAKED_REACT_MARKERS = ["createInvalidHookError", "react-dom.production"];
const FORBIDDEN_BUILTIN_REMOTES = ["cmBuiltinCheckin", "cmBuiltinBoost"];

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

function sha256Buffer(buf) {
  return crypto.createHash("sha256").update(buf).digest("hex");
}

function findOptionalCrawlerBin() {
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
  return null;
}

export function verifyPluginDir(pluginDir) {
  const manifestPath = path.join(pluginDir, "plugin.toml");
  const manifest = parsePluginManifestToml(fs.readFileSync(manifestPath, "utf8"));
  if (manifest.manifest_version !== 1) {
    throw new Error(`${manifestPath}: manifest_version must be 1`);
  }
  if (!manifest.id || !manifest.version) {
    throw new Error(`${manifestPath}: missing id or version`);
  }

  const configSchemaPath = path.join(pluginDir, manifest.config_schema);
  if (!fs.existsSync(configSchemaPath)) {
    throw new Error(`${manifestPath}: missing config_schema at ${configSchemaPath}`);
  }
  const configSchema = JSON.parse(fs.readFileSync(configSchemaPath, "utf8"));
  const schemaErrors = [...validateJsonSchemaBasics(configSchema, configSchemaPath)];

  if (manifest.runtime === "process") {
    const binaries = manifest.process?.binaries ?? {};
    const platforms = Object.keys(binaries);
    if (platforms.length === 0) {
      throw new Error(`${manifestPath}: process plugin must declare at least one [process.binaries.<platform>] entry`);
    }
    for (const plat of platforms) {
      const spec = binaries[plat];
      if (!spec?.path || !spec?.sha256) {
        throw new Error(`${manifestPath}: [process.binaries.${plat}] must specify path and sha256`);
      }
      const binPath = path.join(pluginDir, spec.path);
      if (!fs.existsSync(binPath)) {
        throw new Error(`${manifestPath}: missing declared process binary at ${binPath}`);
      }
      const actualSha = sha256Buffer(fs.readFileSync(binPath));
      if (actualSha !== spec.sha256) {
        throw new Error(`${manifestPath}: sha256 mismatch on ${spec.path} (${actualSha} !== ${spec.sha256})`);
      }
    }
    for (const comp of manifest.components ?? []) {
      if ((comp.permissions ?? []).includes("config")) {
        throw new Error(`${manifestPath}: component '${comp.id}' must not declare 'config' in permissions`);
      }
    }
  } else {
    for (const comp of manifest.components ?? []) {
      if ((comp.permissions ?? []).includes("config")) {
        throw new Error(`${manifestPath}: component '${comp.id}' must not declare 'config' in permissions`);
      }
      const wasmPath = path.join(pluginDir, comp.entry);
      if (!fs.existsSync(wasmPath)) {
        throw new Error(`${manifestPath}: missing declared WASM component at ${wasmPath}`);
      }
      const wasmBytes = fs.readFileSync(wasmPath);
      if (wasmBytes.byteLength < 8 || wasmBytes.subarray(0, 4).toString("latin1") !== "\0asm") {
        throw new Error(`${wasmPath}: invalid WASM magic header`);
      }
      for (const task of comp.tasks ?? []) {
        if (task.input_schema) {
          const taskSchemaPath = path.join(pluginDir, task.input_schema);
          if (!fs.existsSync(taskSchemaPath)) {
            throw new Error(`${manifestPath}: missing task schema at ${taskSchemaPath}`);
          }
          const taskSchema = JSON.parse(fs.readFileSync(taskSchemaPath, "utf8"));
          schemaErrors.push(...validateJsonSchemaBasics(taskSchema, taskSchemaPath));
        }
      }
    }
  }

  if (schemaErrors.length > 0) {
    throw new Error(`JSON schema errors:\n${schemaErrors.join("\n")}`);
  }

  const uiCfg = manifest.ui;
  if (!uiCfg) {
    throw new Error(`${manifestPath}: missing [ui] section`);
  }
  const assetManifestPath = path.join(pluginDir, uiCfg.asset_manifest);
  if (!fs.existsSync(assetManifestPath)) {
    throw new Error(`${manifestPath}: missing UI asset manifest at ${assetManifestPath}`);
  }
  const assetManifest = JSON.parse(fs.readFileSync(assetManifestPath, "utf8"));
  if (assetManifest.version !== 1 || !Array.isArray(assetManifest.files) || assetManifest.files.length === 0) {
    throw new Error(`${assetManifestPath}: invalid asset-manifest payload`);
  }

  const uiAssetsDir = path.join(pluginDir, "ui/assets");
  const declaredAssetPaths = new Set(assetManifest.files.map((item) => item.path));
  for (const file of walkFiles(uiAssetsDir)) {
    if (file.endsWith(".html") || file.endsWith(".map")) {
      throw new Error(`Forbidden file in UI assets: ${file}`);
    }
    const relPath = path.relative(pluginDir, file).split(path.sep).join("/");
    if (!declaredAssetPaths.has(relPath)) {
      throw new Error(`${assetManifestPath}: undeclared stray file in ui/assets/: ${relPath}`);
    }
  }

  let sawRemoteEntry = false;
  for (const item of assetManifest.files) {
    const absPath = path.join(pluginDir, item.path);
    if (!fs.existsSync(absPath)) {
      throw new Error(`${assetManifestPath}: missing declared asset ${item.path}`);
    }
    const bytes = fs.readFileSync(absPath);
    if (bytes.byteLength !== item.size) {
      throw new Error(`${assetManifestPath}: size mismatch on ${item.path} (${bytes.byteLength} !== ${item.size})`);
    }
    const actualSha = sha256Buffer(bytes);
    if (actualSha !== item.sha256) {
      throw new Error(`${assetManifestPath}: sha256 mismatch on ${item.path}`);
    }
    if (item.path === uiCfg.entry) {
      sawRemoteEntry = true;
    }
    if (item.path.endsWith(".js") || item.path.endsWith(".mjs")) {
      const text = bytes.toString("utf8");
      for (const marker of LEAKED_REACT_MARKERS) {
        if (text.includes(marker)) {
          throw new Error(`${absPath}: leaked React runtime marker '${marker}'`);
        }
      }
      for (const forbidden of FORBIDDEN_BUILTIN_REMOTES) {
        if (text.includes(forbidden)) {
          throw new Error(`${absPath}: forbidden builtin remote '${forbidden}'`);
        }
      }
    }
  }

  if (!sawRemoteEntry) {
    throw new Error(`${assetManifestPath}: missing UI entrypoint ${uiCfg.entry}`);
  }

  const remoteEntryText = fs.readFileSync(path.join(pluginDir, uiCfg.entry), "utf8");
  if (!remoteEntryText.includes(uiCfg.remote_name)) {
    throw new Error(`${uiCfg.entry}: does not declare remote_name '${uiCfg.remote_name}'`);
  }

  return manifest;
}

export function verifyDistAndIndex(
  manifests,
  requireDist,
  repoRoot = REPO_ROOT,
  { runCliValidation = true } = {},
) {
  const indexPath = path.join(repoRoot, "registry/index.json");
  const distDir = path.join(repoRoot, "dist");
  const distFiles = fs.existsSync(distDir)
    ? fs.readdirSync(distDir).sort((a, b) => a.localeCompare(b))
    : [];
  const distPackages = distFiles.filter((f) => f.endsWith(".cmplugin"));

  if (!fs.existsSync(indexPath) && distPackages.length === 0) {
    if (requireDist) {
      throw new Error("Expected dist/*.cmplugin and registry/index.json, but neither exists");
    }
    if (distFiles.length > 0) {
      throw new Error(`Orphaned file(s) in dist/ without registry/index.json: ${distFiles.join(", ")}`);
    }
    return { verifiedPackages: 0 };
  }

  if (!fs.existsSync(indexPath)) {
    throw new Error("dist/*.cmplugin exists, but registry/index.json is missing");
  }

  const index = JSON.parse(fs.readFileSync(indexPath, "utf8"));
  if (index.schema_version !== 1 || index.repository?.id !== "official" || !Array.isArray(index.plugins)) {
    throw new Error("registry/index.json has invalid header fields");
  }

  if (index.plugins.length !== manifests.length) {
    throw new Error(
      `registry/index.json has ${index.plugins.length} plugin(s), expected ${manifests.length}`,
    );
  }

  const crawlerBin = runCliValidation ? findOptionalCrawlerBin() : null;

  const expectedDistFiles = new Set();
  let verifiedPackages = 0;
  for (const manifest of manifests) {
    const matches = index.plugins.filter((p) => p.id === manifest.id);
    if (matches.length !== 1) {
      throw new Error(
        `registry/index.json must contain exactly one entry for ${manifest.id}, found ${matches.length}`,
      );
    }
    const entry = matches[0];
    if (entry.version !== manifest.version) {
      throw new Error(
        `registry/index.json version mismatch for ${manifest.id}: ${entry.version} !== ${manifest.version}`,
      );
    }

    const pkgFile = `${manifest.id}-${manifest.version}.cmplugin`;
    expectedDistFiles.add(pkgFile);

    if (
      typeof entry.package_url !== "string" ||
      !entry.package_url.startsWith("https://") ||
      !entry.package_url.endsWith(`/${pkgFile}`)
    ) {
      throw new Error(
        `registry/index.json invalid package_url for ${manifest.id}@${manifest.version}: ${JSON.stringify(entry.package_url)}`,
      );
    }

    const expectedCaps = collectManifestCapabilities(manifest);
    if (
      !Array.isArray(entry.capabilities) ||
      entry.capabilities.length !== expectedCaps.length ||
      entry.capabilities.some((cap, idx) => cap !== expectedCaps[idx])
    ) {
      throw new Error(
        `registry/index.json capabilities mismatch for ${manifest.id}@${manifest.version}`,
      );
    }

    const pkgPath = path.join(distDir, pkgFile);
    if (!fs.existsSync(pkgPath)) {
      throw new Error(`Missing package archive: ${pkgPath}`);
    }
    const actualSha = sha256Buffer(fs.readFileSync(pkgPath));
    if (entry.sha256 !== actualSha) {
      throw new Error(`SHA-256 mismatch in registry/index.json for ${pkgFile}`);
    }

    if (entry.signature_url !== undefined && entry.signature_url !== null) {
      throw new Error(
        `registry/index.json must not declare signature_url for ${manifest.id}@${manifest.version}: ${JSON.stringify(entry.signature_url)}`,
      );
    }

    if (manifest.runtime === "process") {
      if (entry.runtime !== "process") {
        throw new Error(`registry/index.json must set runtime="process" for ${manifest.id}`);
      }
      if (!entry.platforms || typeof entry.platforms !== "object" || Object.keys(entry.platforms).length === 0) {
        throw new Error(`registry/index.json must declare platforms map for process plugin ${manifest.id}`);
      }
      for (const [plat, spec] of Object.entries(entry.platforms)) {
        if (typeof spec?.package_url !== "string" || !spec.package_url.startsWith("https://")) {
          throw new Error(`registry/index.json invalid platforms.${plat}.package_url for ${manifest.id}`);
        }
        if (typeof spec?.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(spec.sha256)) {
          throw new Error(`registry/index.json invalid platforms.${plat}.sha256 for ${manifest.id}`);
        }
      }
    }

    if (crawlerBin) {
      const res = spawnSync(crawlerBin, ["plugin", "validate", pkgPath], { stdio: "inherit" });
      if (res.status !== 0) {
        throw new Error(`crawler-media validation failed for ${pkgPath}`);
      }
    }
    verifiedPackages += 1;
  }

  for (const file of distFiles) {
    if (!expectedDistFiles.has(file)) {
      throw new Error(`Orphaned/unindexed file in dist/: ${file}`);
    }
  }

  return { verifiedPackages };
}

function main() {
  const args = new Set(process.argv.slice(2));
  const requireDist = args.has("--require-dist");

  const pluginDirs = discoverPluginDirs(REPO_ROOT);
  if (pluginDirs.length === 0) {
    throw new Error("No plugins found under plugins/");
  }

  const manifests = pluginDirs.map(verifyPluginDir);
  const { verifiedPackages } = verifyDistAndIndex(manifests, requireDist);

  console.log(
    `[verify-dist] verified ${manifests.length} plugin(s), ${verifiedPackages} packaged archive(s)`,
  );
}

const isEntrypoint =
  process.argv[1] && path.resolve(process.argv[1]) === path.resolve(__filename);
if (isEntrypoint) {
  main();
}
