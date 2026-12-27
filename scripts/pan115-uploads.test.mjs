import assert from "node:assert/strict";
import test from "node:test";
import { describeUpload, queueSummary } from "../plugins/pan115/ui/src/uploadStatus.ts";

test("cloud success, host confirmation, rejection and manual review have distinct labels", () => {
  for (const [status, text, tone] of [
    ["awaiting_ack", "等待宿主确认", "info"],
    ["replaced", "已替换", "ok"],
    ["uploaded", "仅上传", "ok"],
    ["rejected", "宿主已拒绝", "danger"],
    ["needs_review", "待人工核对", "warn"],
    ["failed", "上传失败", "danger"],
  ]) {
    assert.deepEqual(describeUpload(status), { text, tone });
  }
});

test("dashboard exposes a stale action backlog independently of uploads needing review", () => {
  assert.equal(queueSummary({ pending_actions: 2, oldest_pending_age_ms: 7_200_000, needs_review: 3 }),
    "待确认 2 条，最长等待 2 小时，待人工核对 3 项");
  assert.equal(queueSummary({ pending_actions: 0, oldest_pending_age_ms: null, needs_review: 1 }),
    "待人工核对 1 项");
  assert.equal(queueSummary({ pending_actions: 0, oldest_pending_age_ms: null, needs_review: 0 }), "");
});
