import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import {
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

  for (const comp of manifest.components ?? []) {
    if ((comp.permissions ?? []).includes("config")) {
      throw new Error(`${manifestPath}: component '${comp.id}' must not declare 'config' in permissions`);
    }
    const wasmPath = path.join(pluginDir, comp.entry);
    if (fs.existsSync(wasmPath)) {
      const wasmBytes = fs.readFileSync(wasmPath);
      if (wasmBytes.byteLength < 8 || wasmBytes.subarray(0, 4).toString("latin1") !== "\0asm") {
        throw new Error(`${wasmPath}: invalid WASM magic header`);
      }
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
  for (const file of walkFiles(uiAssetsDir)) {
    if (file.endsWith(".html") || file.endsWith(".map")) {
      throw new Error(`Forbidden file in UI assets: ${file}`);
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

function verifyDistAndIndex(manifests, requireDist) {
  const indexPath = path.join(REPO_ROOT, "registry/index.json");
  const distDir = path.join(REPO_ROOT, "dist");
  const distPackages = fs.existsSync(distDir)
    ? fs.readdirSync(distDir).filter((f) => f.endsWith(".cmplugin"))
    : [];

  if (!fs.existsSync(indexPath) && distPackages.length === 0) {
    if (requireDist) {
      throw new Error("Expected dist/*.cmplugin and registry/index.json, but neither exists");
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

  const pubKeyPath = path.join(REPO_ROOT, "keys/official-signing.pub");
  const hasPubKey = fs.existsSync(pubKeyPath);
  const crawlerBin = findOptionalCrawlerBin();

  let verifiedPackages = 0;
  for (const manifest of manifests) {
    const entry = index.plugins.find((p) => p.id === manifest.id && p.version === manifest.version);
    if (!entry) {
      throw new Error(`registry/index.json is missing entry for ${manifest.id}@${manifest.version}`);
    }
    const pkgFile = `${manifest.id}-${manifest.version}.cmplugin`;
    const pkgPath = path.join(distDir, pkgFile);
    if (!fs.existsSync(pkgPath)) {
      throw new Error(`Missing package archive: ${pkgPath}`);
    }
    const actualSha = sha256Buffer(fs.readFileSync(pkgPath));
    if (entry.sha256 !== actualSha) {
      throw new Error(`SHA-256 mismatch in registry/index.json for ${pkgFile}`);
    }
    const sigPath = `${pkgPath}.minisig`;
    if (entry.signature_url) {
      if (!fs.existsSync(sigPath) || fs.statSync(sigPath).size === 0) {
        throw new Error(`Missing or empty signature file required by index.json: ${sigPath}`);
      }
    }
    if (crawlerBin) {
      const args = ["plugin", "validate", pkgPath];
      if (fs.existsSync(sigPath) && hasPubKey) {
        args.push("--trust-key", pubKeyPath);
      }
      const res = spawnSync(crawlerBin, args, { stdio: "inherit" });
      if (res.status !== 0) {
        throw new Error(`crawler-media validation failed for ${pkgPath}`);
      }
    }
    verifiedPackages += 1;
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
