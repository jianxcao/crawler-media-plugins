const states = {
  queued: { text: "排队中", tone: "info" },
  uploading: { text: "上传中", tone: "info" },
  awaiting_ack: { text: "等待宿主确认", tone: "info" },
  uploaded: { text: "仅上传", tone: "ok" },
  replaced: { text: "已替换", tone: "ok" },
  rejected: { text: "宿主已拒绝", tone: "danger" },
  needs_review: { text: "待人工核对", tone: "warn" },
  failed: { text: "上传失败", tone: "danger" },
} as const;

export type UploadStatus = keyof typeof states;

export function describeUpload(status: UploadStatus) {
  return states[status];
}

export interface QueueStats {
  pending_actions: number;
  oldest_pending_age_ms: number | null;
  needs_review: number;
  acknowledged_actions: number;
  processed_events: number;
  uploads: number;
}

function duration(ms: number): string {
  if (ms >= 86_400_000) return `${Math.floor(ms / 86_400_000)} 天`;
  if (ms >= 3_600_000) return `${Math.floor(ms / 3_600_000)} 小时`;
  if (ms >= 60_000) return `${Math.floor(ms / 60_000)} 分钟`;
  return `${Math.floor(ms / 1_000)} 秒`;
}

export function queueSummary(stats: QueueStats): string {
  const parts = [];
  if (stats.pending_actions > 0) {
    parts.push(`待确认 ${stats.pending_actions} 条`);
    if (stats.oldest_pending_age_ms !== null) {
      parts.push(`最长等待 ${duration(stats.oldest_pending_age_ms)}`);
    }
  }
  if (stats.needs_review > 0) parts.push(`待人工核对 ${stats.needs_review} 项`);
  return parts.join("，");
}
