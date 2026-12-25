import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  collectManifestCapabilities,
  parsePluginManifestToml,
  validateJsonSchemaBasics,
} from "./manifest.mjs";
import {
  buildIndexEntry,
  cleanStaleDistArtifacts,
  updateProcessBinaryShaInToml,
} from "./build-all.mjs";
import { verifyDistAndIndex, verifyPluginDir } from "./verify-dist.mjs";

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

test("builds registry index entry matching HTTPS + SHA-256 repository schema", () => {
  const manifest = parsePluginManifestToml(
    fs.readFileSync(path.join(REPO_ROOT, "plugins/boost/plugin.toml"), "utf8"),
  );
  const v = manifest.version;
  const defaultEntry = buildIndexEntry(manifest, "deadbeef");
  assert.equal(
    defaultEntry.package_url,
    `https://raw.githubusercontent.com/jianxcao/crawler-media-plugins/main/dist/cm.boost-${v}.cmplugin`,
  );
  assert.equal("signature_url" in defaultEntry, false);

  const entry = buildIndexEntry(manifest, "deadbeef", "https://example.com/releases/v1.0.0");
  assert.equal(entry.id, "cm.boost");
  assert.equal(entry.package_url, `https://example.com/releases/v1.0.0/cm.boost-${v}.cmplugin`);
  assert.equal("signature_url" in entry, false);
  assert.equal(entry.sha256, "deadbeef");
  assert.ok(entry.capabilities.includes("hooks:download.before"));
  assert.ok(entry.capabilities.includes("task:run:traffic-cycle"));
});

test("official repository no longer ships legacy signing keys", () => {
  assert.equal(fs.existsSync(path.join(REPO_ROOT, "keys/official-signing.pub")), false);
});

test("verifyPluginDir requires declared WASM and rejects stray ui/assets files", () => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "cm-verify-plugin-"));
  try {
    const src = path.join(REPO_ROOT, "plugins/checkin");
    fs.mkdirSync(path.join(tmpDir, "schemas"), { recursive: true });
    fs.mkdirSync(path.join(tmpDir, "components"), { recursive: true });
    fs.mkdirSync(path.join(tmpDir, "ui/assets"), { recursive: true });
    fs.copyFileSync(path.join(src, "plugin.toml"), path.join(tmpDir, "plugin.toml"));
    fs.copyFileSync(
      path.join(src, "schemas/config.schema.json"),
      path.join(tmpDir, "schemas/config.schema.json"),
    );
    fs.copyFileSync(
      path.join(src, "schemas/task.schema.json"),
      path.join(tmpDir, "schemas/task.schema.json"),
    );
    const entryJs = Buffer.from("export const remote = 'cmCheckin';\n");
    const entrySha = crypto.createHash("sha256").update(entryJs).digest("hex");
    fs.writeFileSync(path.join(tmpDir, "ui/assets/remoteEntry.js"), entryJs);
    fs.writeFileSync(
      path.join(tmpDir, "ui/asset-manifest.json"),
      JSON.stringify({
        version: 1,
        files: [
          {
            path: "ui/assets/remoteEntry.js",
            sha256: entrySha,
            size: entryJs.byteLength,
            content_type: "application/javascript",
          },
        ],
      }),
    );

    assert.throws(() => verifyPluginDir(tmpDir), /missing declared WASM component/);

    fs.writeFileSync(
      path.join(tmpDir, "components/checkin.wasm"),
      Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x0d, 0x00, 0x01, 0x00]),
    );
    assert.ok(verifyPluginDir(tmpDir));

    fs.writeFileSync(path.join(tmpDir, "ui/assets/stray.js"), "console.log('stray');\n");
    assert.throws(() => verifyPluginDir(tmpDir), /undeclared stray file/);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test("verifyDistAndIndex supports unsigned HTTPS+SHA256 entries and rejects orphans/mismatches", () => {
  const tmpRepo = fs.mkdtempSync(path.join(os.tmpdir(), "cm-verify-dist-"));
  try {
    const manifest = parsePluginManifestToml(
      fs.readFileSync(path.join(REPO_ROOT, "plugins/checkin/plugin.toml"), "utf8"),
    );
    fs.mkdirSync(path.join(tmpRepo, "dist"), { recursive: true });
    fs.mkdirSync(path.join(tmpRepo, "registry"), { recursive: true });

    const pkgFile = `${manifest.id}-${manifest.version}.cmplugin`;
    const pkgBytes = Buffer.from("fake-cmplugin-archive");
    fs.writeFileSync(path.join(tmpRepo, "dist", pkgFile), pkgBytes);
    const sha = crypto.createHash("sha256").update(pkgBytes).digest("hex");
    const entry = buildIndexEntry(manifest, sha);
    const writeIndex = (plugins) => {
      fs.writeFileSync(
        path.join(tmpRepo, "registry/index.json"),
        JSON.stringify({
          schema_version: 1,
          generated_at: new Date().toISOString(),
          repository: { id: "official", name: "crawler-media Official Plugins" },
          plugins,
        }),
      );
    };

    writeIndex([entry]);
    assert.deepEqual(verifyDistAndIndex([manifest], true, tmpRepo, { runCliValidation: false }), {
      verifiedPackages: 1,
    });

    // Orphaned file in dist/ must fail
    fs.writeFileSync(path.join(tmpRepo, "dist/cm.checkin-1.0.0.cmplugin"), "stale");
    assert.throws(
      () => verifyDistAndIndex([manifest], true, tmpRepo, { runCliValidation: false }),
      /Orphaned\/unindexed file/,
    );
    fs.rmSync(path.join(tmpRepo, "dist/cm.checkin-1.0.0.cmplugin"));

    // Legacy signature_url must be rejected
    writeIndex([{ ...entry, signature_url: `${entry.package_url}.minisig` }]);
    assert.throws(
      () => verifyDistAndIndex([manifest], true, tmpRepo, { runCliValidation: false }),
      /must not declare signature_url/,
    );

    // Capabilities mismatch must fail
    writeIndex([{ ...entry, capabilities: ["read:sites"] }]);
    assert.throws(
      () => verifyDistAndIndex([manifest], true, tmpRepo, { runCliValidation: false }),
      /capabilities mismatch/,
    );
  } finally {
    fs.rmSync(tmpRepo, { recursive: true, force: true });
  }
});

test("cleanStaleDistArtifacts removes older versions and signatures for only the target plugin id", () => {
  const tmpDist = fs.mkdtempSync(path.join(os.tmpdir(), "cm-clean-dist-"));
  try {
    fs.writeFileSync(path.join(tmpDist, "cm.checkin-1.0.1.cmplugin"), "old-1");
    fs.writeFileSync(path.join(tmpDist, "cm.checkin-1.0.2.cmplugin"), "old-2");
    fs.writeFileSync(path.join(tmpDist, "cm.checkin-1.0.2.cmplugin.minisig"), "old-sig");
    fs.writeFileSync(path.join(tmpDist, "cm.checkin-1.0.3-rc.1.cmplugin"), "old-rc");
    fs.writeFileSync(path.join(tmpDist, "cm.boost-1.0.1.cmplugin"), "keep-boost");
    fs.writeFileSync(path.join(tmpDist, "cm.checkin-extra-1.0.0.cmplugin"), "keep-prefix");
    fs.writeFileSync(path.join(tmpDist, "notes.txt"), "keep-other");

    const removed = cleanStaleDistArtifacts(tmpDist, "cm.checkin");
    assert.deepEqual(removed, [
      "cm.checkin-1.0.1.cmplugin",
      "cm.checkin-1.0.2.cmplugin",
      "cm.checkin-1.0.2.cmplugin.minisig",
      "cm.checkin-1.0.3-rc.1.cmplugin",
    ]);

    const remaining = fs.readdirSync(tmpDist).sort((a, b) => a.localeCompare(b));
    assert.deepEqual(remaining, [
      "cm.boost-1.0.1.cmplugin",
      "cm.checkin-extra-1.0.0.cmplugin",
      "notes.txt",
    ]);
  } finally {
    fs.rmSync(tmpDist, { recursive: true, force: true });
  }
});

test("process plugin manifest parsing, sha256 update, verifyPluginDir and index platforms", () => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "cm-verify-process-"));
  try {
    const rawToml = fs.readFileSync(path.join(REPO_ROOT, "plugins/pan115/plugin.toml"), "utf8");
    const parsed = parsePluginManifestToml(rawToml);
    assert.equal(parsed.runtime, "process");
    assert.equal(parsed.id, "cm.pan115");

    const binBytes = Buffer.from("fake-mach-o-binary");
    const binSha = crypto.createHash("sha256").update(binBytes).digest("hex");
    const patchedToml = updateProcessBinaryShaInToml(rawToml, "darwin-arm64", binSha);
    fs.mkdirSync(path.join(tmpDir, "bin"), { recursive: true });
    fs.mkdirSync(path.join(tmpDir, "schemas"), { recursive: true });
    fs.mkdirSync(path.join(tmpDir, "ui/assets"), { recursive: true });
    fs.writeFileSync(path.join(tmpDir, "plugin.toml"), patchedToml);
    fs.writeFileSync(path.join(tmpDir, "bin/cm-pan115-darwin-arm64"), binBytes);
    fs.copyFileSync(
      path.join(REPO_ROOT, "plugins/pan115/schemas/config.schema.json"),
      path.join(tmpDir, "schemas/config.schema.json"),
    );
    const entryJs = Buffer.from("export const remote = 'cmPan115';\n");
    const entrySha = crypto.createHash("sha256").update(entryJs).digest("hex");
    fs.writeFileSync(path.join(tmpDir, "ui/assets/remoteEntry.js"), entryJs);
    fs.writeFileSync(
      path.join(tmpDir, "ui/asset-manifest.json"),
      JSON.stringify({
        version: 1,
        files: [
          {
            path: "ui/assets/remoteEntry.js",
            sha256: entrySha,
            size: entryJs.byteLength,
            content_type: "application/javascript",
          },
        ],
      }),
    );

    const verified = verifyPluginDir(tmpDir);
    assert.equal(verified.runtime, "process");
    const pkgSha = "a".repeat(64);
    const indexEntry = buildIndexEntry(verified, pkgSha);
    assert.equal(indexEntry.runtime, "process");
    assert.equal(
      indexEntry.platforms["darwin-arm64"].package_url,
      indexEntry.package_url,
    );
    assert.equal(indexEntry.platforms["darwin-arm64"].sha256, pkgSha);
    assert.equal("binary_sha256" in indexEntry.platforms["darwin-arm64"], false);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});
