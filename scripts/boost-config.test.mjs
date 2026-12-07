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

test("validateDraft enforces min/max seeders and size bounds globally and across merged rules", () => {
  const badGlobalSeeders = toDraft({ min_seeders: 10, max_seeders: 5 });
  assert.ok(validateDraft(badGlobalSeeders));

  const badGlobalSize = toDraft({ min_size_bytes: 20 * GIB, max_size_bytes: 10 * GIB });
  assert.ok(validateDraft(badGlobalSize));

  const equalGlobalBounds = toDraft({
    min_seeders: 5,
    max_seeders: 5,
    min_size_bytes: 10 * GIB,
    max_size_bytes: 10 * GIB,
  });
  assert.equal(validateDraft(equalGlobalBounds), null);

  // Rule lowers max_seeders below inherited global min_seeders
  const badMergedRuleSeeders = toDraft({
    min_seeders: 8,
    rules: [{ site_id: "s1", max_seeders: 3 }],
  });
  assert.ok(validateDraft(badMergedRuleSeeders));

  // Rule raises min_seeders above inherited global max_seeders
  const badMergedRuleMinSeeders = toDraft({
    min_seeders: 1,
    max_seeders: 5,
    rules: [{ site_id: "s1", min_seeders: 6 }],
  });
  assert.ok(validateDraft(badMergedRuleMinSeeders));

  // Rule overrides min_size_bytes above inherited global max_size_bytes
  const badMergedRuleSize = toDraft({
    max_size_bytes: 10 * GIB,
    rules: [{ site_id: "s1", min_size_bytes: 12 * GIB }],
  });
  assert.ok(validateDraft(badMergedRuleSize));

  // Rule overrides both min and max consistently -> valid
  const validMergedRule = toDraft({
    min_seeders: 10,
    max_seeders: 20,
    min_size_bytes: 5 * GIB,
    max_size_bytes: 10 * GIB,
    rules: [
      {
        site_id: "s1",
        min_seeders: 2,
        max_seeders: 4,
        min_size_bytes: 1 * GIB,
        max_size_bytes: 2 * GIB,
        min_leechers: 3,
        max_pub_age_minutes: 120,
        include_regex: "1080p",
        exclude_regex: "CAM",
        target_uploaded_bytes: 50 * GIB,
        max_download_hours: 12,
        min_avg_upspeed_bytes: 512 * KIB,
        max_inactive_minutes: 30,
        sequential: true,
        first_last_piece: false,
      },
    ],
  });
  assert.equal(validateDraft(validMergedRule), null);
  const payload = toPayload(validMergedRule);
  assert.equal(payload.rules[0].min_leechers, 3);
  assert.equal(payload.rules[0].max_pub_age_minutes, 120);
  assert.equal(payload.rules[0].include_regex, "1080p");
  assert.equal(payload.rules[0].exclude_regex, "CAM");
  assert.equal(payload.rules[0].target_uploaded_bytes, 50 * GIB);
  assert.equal(payload.rules[0].max_download_hours, 12);
  assert.equal(payload.rules[0].min_avg_upspeed_bytes, 512 * KIB);
  assert.equal(payload.rules[0].max_inactive_minutes, 30);
  assert.equal(payload.rules[0].sequential, true);
  assert.equal(payload.rules[0].first_last_piece, false);
});
