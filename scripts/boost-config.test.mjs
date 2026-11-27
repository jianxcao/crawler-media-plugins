import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  emptyRuleDraft,
  GIB,
  KIB,
  toDraft,
  toPayload,
  validateDraft,
} from "../plugins/boost/ui/src/configModel.ts";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "..");

function assertNoNullValues(value, prefix = "$") {
  assert.notEqual(value, null, `${prefix} must not be null`);
  if (Array.isArray(value)) {
    value.forEach((item, idx) => assertNoNullValues(item, `${prefix}[${idx}]`));
  } else if (value && typeof value === "object") {
    for (const [k, v] of Object.entries(value)) {
      assertNoNullValues(v, `${prefix}.${k}`);
    }
  }
}

test("default boost draft produces schema-compliant payload with no nulls", () => {
  const draft = toDraft({});
  const payload = toPayload(draft);
  assertNoNullValues(payload);
  assert.equal(payload.dry_run, true);
  assert.equal(payload.free_mode, "free");
  assert.equal(payload.free_only, true);
  assert.equal(payload.max_active, 20);
  assert.equal(payload.max_adds_per_hour, 10);
  assert.equal(payload.max_adds_per_round, 20);
  assert.deepEqual(payload.categories, []);
  assert.deepEqual(payload.rules, []);
  assert.equal("budget_bytes" in payload, false);
  assert.equal("watermark_low_bytes" in payload, false);
});

test("BrushFlow boost config and rules[] round-trip accurately", () => {
  const schema = JSON.parse(
    fs.readFileSync(path.join(REPO_ROOT, "plugins/boost/schemas/config.schema.json"), "utf8"),
  );
  const allowedTopKeys = new Set(Object.keys(schema.properties));
  const allowedRuleKeys = new Set(Object.keys(schema.properties.rules.items.properties));

  const initial = {
    sites: ["site-1", "site-2"],
    downloader_id: "dl-1",
    dry_run: false,
    budget_bytes: 500 * GIB,
    watermark_low_bytes: 350 * GIB,
    min_free_disk_bytes: 50 * GIB,
    dynamic_delete: true,
    enforce_budget_on_all: true,
    categories: ["tv", "movie", "anime", "documentary", "music", "other"],
    free_mode: "2x_free",
    exclude_hr: true,
    delete_on_free_expired: true,
    auto_cleanup_files: true,
    max_seed_hours: 48,
    target_task_ratio: 2.5,
    target_uploaded_bytes: 100 * GIB,
    relative_directory: "boost/pool",
    category: "brush",
    tags: ["pt", "auto"],
    upload_limit_bytes: 10240 * KIB,
    download_limit_bytes: 51200 * KIB,
    sequential: true,
    first_last_piece: true,
    rules: [
      {
        site_id: "site-1",
        enabled: true,
        free_mode: "any",
        exclude_hr: false,
        delete_on_free_expired: true,
        max_adds_per_round: 5,
        active_hours: "01:00-07:30",
        tags: ["vip"],
      },
    ],
  };

  const draft = toDraft(initial);
  assert.equal(validateDraft(draft), null);
  const payload = toPayload(draft);
  assertNoNullValues(payload);

  for (const key of Object.keys(payload)) {
    assert.ok(allowedTopKeys.has(key), `unexpected top-level key '${key}'`);
  }
  assert.equal(payload.budget_bytes, 500 * GIB);
  assert.equal(payload.watermark_low_bytes, 350 * GIB);
  assert.equal(payload.dynamic_delete, true);
  assert.equal(payload.free_mode, "2x_free");
  assert.equal(payload.free_only, true);
  assert.equal(payload.delete_on_free_expired, true);
  assert.deepEqual(payload.categories, ["tv", "movie", "anime", "documentary", "music", "other"]);

  const rules = payload.rules;
  assert.equal(rules.length, 1);
  for (const key of Object.keys(rules[0])) {
    assert.ok(allowedRuleKeys.has(key), `unexpected rule key '${key}'`);
  }
  assert.equal(rules[0].free_mode, "any");
  assert.equal(rules[0].free_only, false);
  assert.equal(rules[0].exclude_hr, false);
  assert.equal(rules[0].delete_on_free_expired, true);
  assert.equal("sequential" in rules[0], false);
  assert.equal("min_seeders" in rules[0], false);
});

test("validateDraft catches watermark > budget, bad active_hours, duplicate rules, and >16 rules", () => {
  const d1 = toDraft({ budget_bytes: 100 * GIB, watermark_low_bytes: 150 * GIB });
  assert.ok(validateDraft(d1));

  const d2 = toDraft({ active_hours: "25:99-01:00" });
  assert.ok(validateDraft(d2));

  const d3 = toDraft({});
  d3.rules = [emptyRuleDraft("s1"), emptyRuleDraft("s1")];
  assert.ok(validateDraft(d3));

  const d4 = toDraft({});
  d4.rules = Array.from({ length: 17 }, (_, i) => emptyRuleDraft(`s-${i}`));
  assert.ok(validateDraft(d4));
});
