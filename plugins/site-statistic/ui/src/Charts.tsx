import type { PrecisionWarning, TrendPoint } from "./shared";
import { CHART_COLORS, formatBytes, formatTraffic } from "./shared";

export interface DonutSlice {
  label: string;
  value: number;
  approximate?: boolean;
}

export function DonutChart({
  title,
  totalLabel,
  slices,
}: {
  title: string;
  totalLabel: string;
  slices: DonutSlice[];
}) {
  const positive = slices.filter((s) => s.value > 0);
  const total = positive.reduce((acc, s) => acc + s.value, 0);
  const radius = 42;
  const circumference = 2 * Math.PI * radius;

  let offset = 0;
  const segments = positive.map((slice, idx) => {
    const ratio = total > 0 ? slice.value / total : 0;
    const len = ratio * circumference;
    const seg = {
      key: `${slice.label}-${idx}`,
      color: CHART_COLORS[idx % CHART_COLORS.length],
      dashArray: `${len} ${Math.max(0, circumference - len)}`,
      dashOffset: -offset,
      label: slice.label,
      value: slice.value,
      approximate: Boolean(slice.approximate),
    };
    offset += len;
    return seg;
  });

  return (
    <div className="cm-stat-chart-card">
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "baseline", flexWrap: "wrap", gap: 6, marginBottom: 10 }}>
        <strong style={{ fontSize: 13 }}>{title}</strong>
        <span className="cm-stat-muted">{totalLabel}</span>
      </div>
      {positive.length === 0 ? (
        <div className="cm-stat-muted" style={{ padding: "28px 0", textAlign: "center" }}>
          暂无数据
        </div>
      ) : (
        <div className="cm-stat-donut-wrap">
          <svg width="110" height="110" viewBox="0 0 110 110" role="img" aria-label={title}>
            <circle
              cx="55"
              cy="55"
              r={radius}
              fill="none"
              stroke="rgba(148,163,184,0.18)"
              strokeWidth="16"
            />
            <g transform="rotate(-90 55 55)">
              {segments.map((seg) => (
                <circle
                  key={seg.key}
                  cx="55"
                  cy="55"
                  r={radius}
                  fill="none"
                  stroke={seg.color}
                  strokeWidth="16"
                  strokeDasharray={seg.dashArray}
                  strokeDashoffset={seg.dashOffset}
                />
              ))}
            </g>
          </svg>
          <div className="cm-stat-legend">
            {segments.slice(0, 8).map((seg) => (
              <div key={seg.key} className="cm-stat-legend-item">
                <span style={{ display: "inline-flex", alignItems: "center", minWidth: 0 }}>
                  <span className="cm-stat-dot" style={{ background: seg.color }} />
                  <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                    {seg.approximate ? `≈ ${seg.label}` : seg.label}
                  </span>
                </span>
                <span className="cm-stat-muted">
                  {formatTraffic(seg.value, seg.approximate, true)}
                </span>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

export function TrendChart({ trend }: { trend: TrendPoint[] }) {
  const maxVal = trend.reduce(
    (m, p) => Math.max(m, p.upload_delta, p.download_delta),
    0,
  );
  return (
    <div className="cm-stat-chart-card">
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 6, marginBottom: 4 }}>
        <strong style={{ fontSize: 13 }}>近 7 日上传 / 下载增量趋势</strong>
        <span className="cm-stat-muted" style={{ display: "inline-flex", gap: 10 }}>
          <span>
            <span className="cm-stat-dot" style={{ background: "#16a34a" }} />
            上传
          </span>
          <span>
            <span className="cm-stat-dot" style={{ background: "#dc2626" }} />
            下载
          </span>
        </span>
      </div>
      {trend.length === 0 || maxVal === 0 ? (
        <div className="cm-stat-muted" style={{ padding: "32px 0", textAlign: "center" }}>
          暂无历史增量趋势数据
        </div>
      ) : (
        <div className="cm-stat-bars">
          {trend.map((p) => {
            const upH = Math.round((p.upload_delta / maxVal) * 96);
            const dlH = Math.round((p.download_delta / maxVal) * 96);
            const shortDate = p.date.length >= 10 ? p.date.slice(5) : p.date;
            return (
              <div
                key={p.date}
                className="cm-stat-bar-col"
                title={`${p.date} · 上传 ${formatBytes(p.upload_delta)} / 下载 ${formatBytes(p.download_delta)}`}
              >
                <div className="cm-stat-bar-pair">
                  <div className="cm-stat-bar-up" style={{ height: p.upload_delta > 0 ? Math.max(4, upH) : 2 }} />
                  <div className="cm-stat-bar-down" style={{ height: p.download_delta > 0 ? Math.max(4, dlH) : 2 }} />
                </div>
                <span className="cm-stat-muted">{shortDate}</span>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

export function PrecisionBanner({
  note,
  warnings,
}: {
  note: string | null;
  warnings: PrecisionWarning[];
}) {
  if (!note || warnings.length === 0) return null;
  return (
    <div className="cm-stat-alert" role="note">
      <div style={{ fontWeight: 600, marginBottom: 4 }}>精度提示</div>
      <div>{note}</div>
      <div style={{ marginTop: 6, display: "flex", flexDirection: "column", gap: 2 }}>
        {warnings.map((w) => (
          <div key={`${w.site_id}-${w.field}`}>{w.text}</div>
        ))}
      </div>
    </div>
  );
}
