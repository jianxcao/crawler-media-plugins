import "./style.css";

import { useCallback, useEffect, useRef, useState } from "react";
import type { OptionView, PluginSurfaceProps } from "@crawler-media/plugin-ui-sdk";
import { isTerminalOperation } from "@crawler-media/plugin-ui-sdk";
import {
  ActionBar,
  Card,
  DataTable,
  EmptyState,
  PageHeader,
  StatBadge,
  StatusPill,
} from "@crawler-media/plugin-ui-kit";

import {
  type BoostFullSnapshot,
  type BoostLastCycleDto,
  type BoostTaskDto,
  diskStatusLabel,
  diskStatusTone,
  formatBytes,
  formatCountdown,
  formatRatio,
  formatSpeed,
  protectionDetailBadges,
  protectionLabel,
  protectionTone,
  reservationStageLabel,
  taskStateLabel,
} from "./shared";

function formatProgress(permille: number | null | undefined): string {
  if (permille === null || permille === undefined || !Number.isFinite(permille)) return "-";
  return `${(permille / 10).toFixed(1)}%`;
}

function formatCycleSkipHint(cycle: BoostLastCycleDto): string {
  const reasons: string[] = [];
  if (cycle.skipped_disk) reasons.push("磁盘不足跳过");
  if (cycle.skipped_quota) reasons.push("配额已满跳过");
  const mode = cycle.dry_run ? "模拟模式" : "真实投递";
  return reasons.length > 0 ? `${mode} · ${reasons.join("、")}` : mode;
}

function formatCycleSkipCount(cycle: BoostLastCycleDto): string {
  const skipped = (cycle.skipped_disk ? 1 : 0) + (cycle.skipped_quota ? 1 : 0);
  if (skipped === 0) return "未跳过";
  if (cycle.skipped_disk && cycle.skipped_quota) return "磁盘/配额";
  return cycle.skipped_disk ? "磁盘" : "配额";
}

function BoostTasksSection({
  tasks,
  reservations,
  loading,
  busy,
  onCleanup,
}: {
  tasks: BoostTaskDto[];
  reservations: NonNullable<BoostFullSnapshot["reservations"]>;
  loading: boolean;
  busy: string | null;
  onCleanup: (task: BoostTaskDto, mode: "task-only" | "files") => void;
}) {
  return (
    <>
      <Card title={`托管刷流任务 (${tasks.length})`}>
        {tasks.length === 0 && !loading ? (
          <EmptyState
            title="暂无托管刷流任务"
            description="配置好站点、下载器预算与选种规则后，点击「立即运行」或等待调度周期开始抓取。"
          />
        ) : (
          <DataTable
            rows={tasks}
            getRowKey={(row) => row.task_id}
            columns={[
              {
                key: "info_hash",
                header: "种子 / 状态",
                render: (row) => (
                  <div className="cm-boost-cell">
                    <strong>{row.title?.trim() || row.info_hash.slice(0, 12)}</strong>
                    <span className="cm-boost-muted">
                      {row.info_hash.slice(0, 10)} · {taskStateLabel(row.state)} · {formatProgress(row.progress_permille)}
                      {row.category ? ` · ${row.category}` : ""}
                    </span>
                  </div>
                ),
              },
              {
                key: "speeds",
                header: "实时速率",
                render: (row) => (
                  <div className="cm-boost-cell">
                    <span>↑ {formatSpeed(row.upload_speed)}</span>
                    <span className="cm-boost-muted">↓ {formatSpeed(row.download_speed)}</span>
                  </div>
                ),
              },
              {
                key: "bytes",
                header: "大小 / 上传 / 分享率",
                render: (row) => (
                  <div className="cm-boost-cell">
                    <span>
                      {formatBytes(row.task_bytes)} · ↑ {formatBytes(row.uploaded_bytes)}
                    </span>
                    <span className="cm-boost-muted">
                      分享率 {formatRatio(row)}
                      {row.retained_bytes > 0 ? ` · 保留 ${formatBytes(row.retained_bytes)}` : ""}
                    </span>
                  </div>
                ),
              },
              {
                key: "free_until",
                header: "Free / 保种",
                render: (row) => (
                  <div className="cm-boost-cell">
                    <span>Free: {formatCountdown(row.free_until)}</span>
                    <span className="cm-boost-muted">保种: {formatCountdown(row.hold_until)}</span>
                  </div>
                ),
              },
              {
                key: "protection",
                header: "保护状态",
                render: (row) => {
                  const details = protectionDetailBadges(row);
                  return (
                    <div className="cm-boost-row">
                      <StatusPill
                        label={protectionLabel(row.protection_state)}
                        tone={protectionTone(row.protection_state)}
                      />
                      {details.map((badge) => (
                        <StatusPill key={badge.key} label={badge.label} tone={badge.tone} />
                      ))}
                    </div>
                  );
                },
              },
              {
                key: "actions",
                header: "操作",
                align: "right",
                render: (row) => (
                  <div className="cm-boost-row" style={{ justifyContent: "flex-end" }}>
                    <button
                      type="button"
                      className="cm-plugin-btn"
                      disabled={busy !== null}
                      onClick={() => onCleanup(row, "task-only")}
                    >
                      仅删任务
                    </button>
                    <button
                      type="button"
                      className="cm-plugin-btn"
                      data-tone="danger"
                      disabled={busy !== null}
                      onClick={() => onCleanup(row, "files")}
                    >
                      清理文件
                    </button>
                  </div>
                ),
              },
            ]}
          />
        )}
      </Card>

      {reservations.length > 0 && (
        <Card title={`活跃空间预留 (${reservations.length})`}>
          <DataTable
            rows={reservations}
            getRowKey={(r) => r.operation_id}
            columns={[
              { key: "op", header: "操作 ID", render: (r) => r.operation_id },
              { key: "stage", header: "阶段", render: (r) => reservationStageLabel(r.stage) },
              {
                key: "bytes",
                header: "预留大小",
                render: (r) => formatBytes(r.reserved_bytes),
              },
            ]}
          />
        </Card>
      )}
    </>
  );
}

function BoostFiltersAndStats({
  snapshot,
  sites,
  downloaders,
  siteFilter,
  downloaderFilter,
  onSiteFilter,
  onDownloaderFilter,
}: {
  snapshot: BoostFullSnapshot | null;
  sites: OptionView[];
  downloaders: OptionView[];
  siteFilter: string;
  downloaderFilter: string;
  onSiteFilter: (v: string) => void;
  onDownloaderFilter: (v: string) => void;
}) {
  const tasks = snapshot?.tasks ?? [];
  const totalUpSpeed = tasks.reduce((sum, t) => sum + (t.upload_speed ?? 0), 0);
  const totalDlSpeed = tasks.reduce((sum, t) => sum + (t.download_speed ?? 0), 0);
  const effectiveCycle = snapshot?.last_cycle ?? null;

  return (
    <>
      <Card title="筛选范围">
        <div className="cm-boost-row">
          <select
            aria-label="按站点筛选"
            value={siteFilter}
            onChange={(e) => onSiteFilter(e.target.value)}
            className="cm-boost-select"
            style={{ width: "auto", minWidth: 180 }}
          >
            <option value="">全部站点</option>
            {sites.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}
              </option>
            ))}
          </select>
          <select
            aria-label="按下载器筛选"
            value={downloaderFilter}
            onChange={(e) => onDownloaderFilter(e.target.value)}
            className="cm-boost-select"
            style={{ width: "auto", minWidth: 180 }}
          >
            <option value="">全部下载器</option>
            {downloaders.map((d) => (
              <option key={d.id} value={d.id}>
                {d.name}
              </option>
            ))}
          </select>
        </div>
      </Card>

      {snapshot && (
        <div className="cm-boost-stats">
          <StatBadge label="实时上传速率" value={`↑ ${formatSpeed(totalUpSpeed)}`} />
          <StatBadge label="实时下载速率" value={`↓ ${formatSpeed(totalDlSpeed)}`} />
          <StatBadge label="已占用配额" value={formatBytes(snapshot.used_bytes)} />
          <StatBadge label="预留中空间" value={formatBytes(snapshot.reserved_bytes)} />
          <StatBadge
            label="待删保留文件"
            value={formatBytes(snapshot.retained_file_bytes)}
            tone={(snapshot.retained_file_bytes ?? 0) > 0 ? "warn" : "neutral"}
          />
          <StatBadge
            label="磁盘可用"
            value={formatBytes(snapshot.disk.available_bytes)}
            hint={`rev #${snapshot.revision}`}
          />
          {effectiveCycle && (
            <>
              <StatBadge
                label="最近添种 / 跳过"
                value={`${effectiveCycle.added ?? 0} / ${formatCycleSkipCount(effectiveCycle)}`}
                hint={formatCycleSkipHint(effectiveCycle)}
                tone={effectiveCycle.skipped_disk || effectiveCycle.skipped_quota ? "warn" : "neutral"}
              />
              <StatBadge
                label="最近淘汰 / 删文件"
                value={`${effectiveCycle.evicted_tasks ?? 0} / ${effectiveCycle.cleaned_files_tasks ?? 0}`}
                tone={(effectiveCycle.evicted_tasks ?? 0) > 0 ? "warn" : "neutral"}
              />
            </>
          )}
        </div>
      )}
    </>
  );
}

function useBoostOperations(
  host: PluginSurfaceProps["host"],
  refresh: () => Promise<void>,
  setBusy: (v: string | null) => void,
  setError: (v: string | null) => void,
) {
  const unwatchRef = useRef<(() => void) | null>(null);
  const refreshRef = useRef(refresh);
  refreshRef.current = refresh;

  useEffect(() => {
    return () => {
      unwatchRef.current?.();
      unwatchRef.current = null;
    };
  }, []);

  async function runCycleNow() {
    setBusy("cycle");
    setError(null);
    try {
      const op = await host.tasks.run(
        "traffic-cycle",
        {},
        { expectedRevision: "0", idempotencyKey: `boost-cycle-${Date.now()}` },
      );
      host.ui.toast({ message: `已调度刷流巡检 (${op.operation_id})`, level: "info" });
      unwatchRef.current?.();
      unwatchRef.current = host.operations.watch(op.operation_id, (snap) => {
        if (isTerminalOperation(snap.state)) {
          unwatchRef.current?.();
          unwatchRef.current = null;
          setBusy(null);
          if (snap.state === "succeeded") {
            host.ui.toast({ message: "刷流巡检执行完成", level: "info" });
          } else {
            const stateLabel =
              snap.state === "rejected"
                ? "被拒绝"
                : snap.state === "cancelled"
                  ? "已取消"
                  : "执行失败";
            const msg = snap.error?.trim() || `刷流巡检${stateLabel}`;
            setError(msg);
            host.ui.toast({ message: msg, level: "error" });
          }
          void refreshRef.current();
        }
      });
    } catch (err) {
      setBusy(null);
      const msg = (err as Error).message || "触发巡检失败";
      setError(msg);
      host.ui.toast({ message: msg, level: "error" });
    }
  }

  async function cleanupTask(task: BoostTaskDto, mode: "task-only" | "files") {
    setBusy(`${mode}:${task.task_id}`);
    setError(null);
    try {
      const resolved = await host.objects.resolve("owned_download", task.task_id, String(task.revision));
      const res = await host.downloads.cleanup({ owned_task_handles: [resolved.handle], mode });
      if (res.status === "submitted") {
        host.ui.toast({
          message:
            mode === "files"
              ? `已提交文件彻底清理 (${res.operation.operation_id})`
              : `已提交删除任务 (${res.operation.operation_id})`,
          level: "info",
        });
        await refresh();
      }
    } catch (err) {
      const msg = (err as Error).message || "清理操作失败";
      setError(msg);
      host.ui.toast({ message: msg, level: "error" });
    } finally {
      setBusy(null);
    }
  }

  return { runCycleNow, cleanupTask };
}

export default function BoostPage({ host }: PluginSurfaceProps) {
  const [snapshot, setSnapshot] = useState<BoostFullSnapshot | null>(null);
  const [sites, setSites] = useState<OptionView[]>([]);
  const [downloaders, setDownloaders] = useState<OptionView[]>([]);
  const [siteFilter, setSiteFilter] = useState("");
  const [downloaderFilter, setDownloaderFilter] = useState("");
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const reqSeqRef = useRef(0);

  const refresh = useCallback(async () => {
    const seq = ++reqSeqRef.current;
    setLoading(true);
    setError(null);
    try {
      const input: { site_id?: string; downloader_id?: string } = {};
      if (siteFilter) input.site_id = siteFilter;
      if (downloaderFilter) input.downloader_id = downloaderFilter;
      const [snapRes, siteRes, dlRes] = await Promise.all([
        host.query("boost.snapshot", input),
        host.catalogs.list("sites", { limit: 100 }).catch(() => ({ items: [] })),
        host.catalogs.list("downloaders", { limit: 100 }).catch(() => ({ items: [] })),
      ]);
      if (seq !== reqSeqRef.current) return;
      setSnapshot(snapRes as unknown as BoostFullSnapshot);
      setSites(siteRes.items);
      setDownloaders(dlRes.items);
    } catch (err) {
      if (seq !== reqSeqRef.current) return;
      setError((err as Error).message || "读取刷流快照失败");
    } finally {
      if (seq === reqSeqRef.current) {
        setLoading(false);
      }
    }
  }, [host, siteFilter, downloaderFilter]);

  useEffect(() => {
    void refresh();
    return () => {
      reqSeqRef.current += 1;
    };
  }, [refresh]);

  const { runCycleNow, cleanupTask } = useBoostOperations(
    host,
    refresh,
    setBusy,
    setError,
  );

  return (
    <div className="cm-boost-shell">
      <PageHeader
        title="自动刷流控制台 (cm.boost)"
        subtitle="实时速率、分享率、Free 倒计时、动态淘汰与配额安全清理"
        badge={
          snapshot ? (
            <StatusPill
              label={`磁盘: ${diskStatusLabel(snapshot.disk.status)}`}
              tone={diskStatusTone(snapshot.disk.status)}
            />
          ) : undefined
        }
        actions={
          <ActionBar
            items={[
              { id: "refresh", label: "刷新快照", loading, onClick: () => void refresh() },
              {
                id: "run-cycle",
                label: "立即运行",
                tone: "primary",
                loading: busy === "cycle",
                disabled: busy !== null,
                onClick: () => void runCycleNow(),
              },
            ]}
          />
        }
      />

      <BoostFiltersAndStats
        snapshot={snapshot}
        sites={sites}
        downloaders={downloaders}
        siteFilter={siteFilter}
        downloaderFilter={downloaderFilter}
        onSiteFilter={setSiteFilter}
        onDownloaderFilter={setDownloaderFilter}
      />

      {error && (
        <Card title="操作提示">
          <p role="alert">{error}</p>
        </Card>
      )}

      <BoostTasksSection
        tasks={snapshot?.tasks ?? []}
        reservations={snapshot?.reservations ?? []}
        loading={loading}
        busy={busy}
        onCleanup={(row, mode) => void cleanupTask(row, mode)}
      />
    </div>
  );
}
