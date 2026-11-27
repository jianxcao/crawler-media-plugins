import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  collectManifestCapabilities,
  parsePluginManifestToml,
  validateJsonSchemaBasics,
} from "./manifest.mjs";
import { buildIndexEntry } from "./build-all.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "..");

test("parses plugin.toml manifests and collects deduplicated capabilities", () => {
  for (const name of ["checkin", "boost"]) {
    const raw = fs.readFileSync(path.join(REPO_ROOT, "plugins", name, "plugin.toml"), "utf8");
    const parsed = parsePluginManifestToml(raw);
    assert.equal(parsed.manifest_version, 1);
    assert.ok(parsed.id.startsWith("cm."));
    assert.ok(Array.isArray(parsed.components) && parsed.components.length >= 1);
    assert.ok(parsed.ui?.remote_name);
    for (const comp of parsed.components) {
      assert.equal(
        (comp.permissions ?? []).includes("config"),
        false,
        `${name} must not declare implicit 'config' permission`,
      );
    }
    const caps = collectManifestCapabilities(parsed);
    assert.equal(caps.length, new Set(caps).size);
  }
});

test("validates plugin JSON schemas have single types and no additionalProperties:true", () => {
  for (const name of ["checkin", "boost"]) {
    const dir = path.join(REPO_ROOT, "plugins", name, "schemas");
    for (const file of fs.readdirSync(dir).filter((f) => f.endsWith(".json"))) {
      const schema = JSON.parse(fs.readFileSync(path.join(dir, file), "utf8"));
      const errs = validateJsonSchemaBasics(schema, `${name}/${file}`);
      assert.deepEqual(errs, []);
    }
  }
});

test("builds registry index entry matching repository schema", () => {
  const manifest = parsePluginManifestToml(
    fs.readFileSync(path.join(REPO_ROOT, "plugins/boost/plugin.toml"), "utf8"),
  );
  const defaultEntry = buildIndexEntry(manifest, "deadbeef", true);
  assert.equal(
    defaultEntry.package_url,
    "https://raw.githubusercontent.com/jianxcao/crawler-media-plugins/main/dist/cm.boost-1.0.0.cmplugin",
  );
  assert.equal(
    defaultEntry.signature_url,
    "https://raw.githubusercontent.com/jianxcao/crawler-media-plugins/main/dist/cm.boost-1.0.0.cmplugin.minisig",
  );

  const entry = buildIndexEntry(manifest, "deadbeef", true, "https://example.com/releases/v1.0.0");
  assert.equal(entry.id, "cm.boost");
  assert.equal(entry.package_url, "https://example.com/releases/v1.0.0/cm.boost-1.0.0.cmplugin");
  assert.equal(
    entry.signature_url,
    "https://example.com/releases/v1.0.0/cm.boost-1.0.0.cmplugin.minisig",
  );
  assert.equal(entry.sha256, "deadbeef");
  assert.ok(entry.capabilities.includes("hooks:download.before"));
  assert.ok(entry.capabilities.includes("task:run:traffic-cycle"));

  const unsignedEntry = buildIndexEntry(manifest, "deadbeef", false, "https://example.com/releases/v1.0.0");
  assert.equal(unsignedEntry.signature_url, null);
});
