//! Pure `no_std + alloc` logic for `cm.site-statistic` matching MoviePilot SiteStatistic v1.9.7.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

pub const PB_STEP: f64 = 1_125_899_906_842.624; // 1024^5 / 1000
pub const PB_THRESHOLD: f64 = 1_099_511_627_776_000.0; // 1000 * 1024^4
pub const PRECISION_NOTE: &str = "≈ 表示两期读数疑似经过 PB 舍入，显示步长约 1.02T；两期差值的误差可达一个步长，读数未变不代表没有流量，无法据此还原真实单日增量。";

pub const KV_DATES_INDEX: &str = "dates_index";
pub const KV_LAST_NOTIFY: &str = "last_notify";

pub fn snap_key(date: &str) -> String {
    format!("snap:{date}")
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct PluginConfig {
    #[serde(default = "default_dashboard_type")]
    pub dashboard_type: String,
    #[serde(default)]
    pub notify_type: String,
    #[serde(default = "default_tz_offset")]
    pub timezone_offset_minutes: i32,
    #[serde(default = "default_retain_days")]
    pub retain_days: usize,
    #[serde(default)]
    pub site_ids: Vec<String>,
}

fn default_dashboard_type() -> String {
    "today".to_string()
}

fn default_tz_offset() -> i32 {
    480
}

fn default_retain_days() -> usize {
    30
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self {
            dashboard_type: default_dashboard_type(),
            notify_type: String::new(),
            timezone_offset_minutes: default_tz_offset(),
            retain_days: default_retain_days(),
            site_ids: Vec::new(),
        }
    }
}

pub fn parse_config(raw: &str) -> PluginConfig {
    let mut cfg: PluginConfig = serde_json::from_str(raw).unwrap_or_default();
    if !matches!(cfg.dashboard_type.as_str(), "today" | "total" | "all") {
        cfg.dashboard_type = "today".to_string();
    }
    if !matches!(cfg.notify_type.as_str(), "" | "inc" | "all") {
        cfg.notify_type.clear();
    }
    cfg.timezone_offset_minutes = cfg.timezone_offset_minutes.clamp(-720, 840);
    cfg.retain_days = cfg.retain_days.clamp(7, 90);
    cfg
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct TaskPayload {
    #[serde(default)]
    pub site_id: Option<String>,
    #[serde(default = "default_true")]
    pub force_refresh: bool,
    #[serde(default)]
    pub send_notify: Option<bool>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct SiteDailySnapshot {
    pub site_id: String,
    pub name: String,
    pub updated_day: String,
    pub observed_at_ms: u64,
    pub uploaded: Option<u64>,
    pub downloaded: Option<u64>,
    pub ratio: Option<f64>,
    pub bonus: Option<f64>,
    pub seeding: Option<u32>,
    pub seeding_size: Option<u64>,
    pub username: Option<String>,
    pub user_level: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct LastNotifyState {
    pub date: String,
    pub notify_type: String,
    pub fingerprint: String,
    pub sent_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SiteRowSummary {
    pub site_id: String,
    pub name: String,
    pub updated_day: String,
    pub prev_day: Option<String>,
    pub username: Option<String>,
    pub user_level: Option<String>,
    pub uploaded: Option<u64>,
    pub downloaded: Option<u64>,
    pub upload_delta: Option<u64>,
    pub download_delta: Option<u64>,
    pub upload_approximate: bool,
    pub download_approximate: bool,
    pub ratio: Option<f64>,
    pub bonus: Option<f64>,
    pub seeding: Option<u32>,
    pub seeding_size: Option<u64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PrecisionWarning {
    pub site_id: String,
    pub name: String,
    pub field: String,
    pub prev_day: String,
    pub current_day: String,
    pub delta_bytes: u64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrendPoint {
    pub date: String,
    pub upload_delta: u64,
    pub download_delta: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NotifyResult {
    pub sent: bool,
    pub mode: String,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SummaryResponse {
    pub today: String,
    pub data_date_label: String,
    pub dashboard_type: String,
    pub notify_type: String,
    pub total_uploaded: u64,
    pub total_downloaded: u64,
    pub total_seeding: u64,
    pub total_seeding_size: u64,
    pub today_upload_delta: u64,
    pub today_download_delta: u64,
    pub upload_approximate: bool,
    pub download_approximate: bool,
    pub precision_note: Option<String>,
    pub precision_warnings: Vec<PrecisionWarning>,
    pub sites: Vec<SiteRowSummary>,
    pub trend: Vec<TrendPoint>,
    pub last_notify: Option<LastNotifyState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify_result: Option<NotifyResult>,
}

pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

pub fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    (year, m as u32, d as u32)
}

pub fn date_from_epoch_ms(epoch_ms: u64, tz_offset_minutes: i32) -> String {
    let secs = (epoch_ms / 1000) as i64 + i64::from(tz_offset_minutes) * 60;
    let days = secs.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn parse_date_days(date: &str) -> Option<i64> {
    let mut parts = date.split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

pub fn format_days(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn add_days(date: &str, delta: i64) -> Option<String> {
    Some(format_days(parse_date_days(date)? + delta))
}

pub fn prune_dates(mut dates: Vec<String>, retain_days: usize) -> (Vec<String>, Vec<String>) {
    dates.sort();
    dates.dedup();
    if dates.len() <= retain_days {
        return (dates, Vec::new());
    }
    let drop_count = dates.len() - retain_days;
    let removed = dates.drain(..drop_count).collect();
    (dates, removed)
}

/// Checks whether a single reading appears quantized to 3-decimal PiB steps (>= 1000 TiB).
pub fn is_pb_quantized(value: f64) -> bool {
    if !value.is_finite() || value < PB_THRESHOLD {
        return false;
    }
    let nearest = round_nearest(value / PB_STEP) * PB_STEP;
    let tol = (2.0 * f64_ulp(value)).max(1.0);
    (value - nearest).abs() <= tol
}

fn round_nearest(x: f64) -> f64 {
    if !x.is_finite() || x.abs() >= 18_446_744_073_709_551_616.0 {
        return x;
    }
    if x >= 0.0 {
        let t = x as u64 as f64;
        if x - t >= 0.5 { t + 1.0 } else { t }
    } else {
        let t = (-x) as u64 as f64;
        if (-x) - t >= 0.5 { -(t + 1.0) } else { -t }
    }
}

fn f64_ulp(x: f64) -> f64 {
    let bits = x.abs().to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32;
    if exp == 0 || exp == 0x7ff {
        return 1.0;
    }
    let ulp_exp = (exp - 52).max(1) as u64;
    f64::from_bits(ulp_exp << 52)
}

pub fn pair_is_approximate(prev: Option<u64>, cur: Option<u64>) -> bool {
    let (Some(p), Some(c)) = (prev, cur) else {
        return false;
    };
    if c < p {
        return false;
    }
    is_pb_quantized(p as f64) && is_pb_quantized(c as f64)
}

/// Find the most recent valid prior snapshot up to 7 calendar days before `current_day`.
pub fn find_previous_snapshot<'a>(
    site_id: &str,
    current_day: &str,
    history: &'a BTreeMap<String, BTreeMap<String, SiteDailySnapshot>>,
) -> Option<&'a SiteDailySnapshot> {
    for back in 1..=7 {
        let day = add_days(current_day, -back)?;
        if let Some(snap) = history.get(&day).and_then(|m| m.get(site_id))
            && snap.error.is_none()
        {
            return Some(snap);
        }
    }
    None
}

pub fn compute_direction_delta(prev: Option<u64>, cur: Option<u64>) -> Option<u64> {
    let p = prev.filter(|v| *v > 0)?;
    let c = cur?;
    Some(c.saturating_sub(p))
}

pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;
    const PIB: f64 = TIB * 1024.0;
    let v = bytes as f64;
    if v >= PIB {
        format!("{:.2} PB", v / PIB)
    } else if v >= TIB {
        format!("{:.2} TB", v / TIB)
    } else if v >= GIB {
        format!("{:.2} GB", v / GIB)
    } else if v >= MIB {
        format!("{:.2} MB", v / MIB)
    } else if v >= KIB {
        format!("{:.2} KB", v / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_traffic(bytes: u64, approximate: bool, is_increment: bool) -> String {
    if approximate && is_increment && bytes == 0 {
        return "≈ 读数未变（实际增量未知）".to_string();
    }
    if approximate {
        format!("≈ {}", format_bytes(bytes))
    } else {
        format_bytes(bytes)
    }
}

pub fn build_summary(
    today: &str,
    cfg: &PluginConfig,
    active_site_ids: &[(String, String)],
    history: &BTreeMap<String, BTreeMap<String, SiteDailySnapshot>>,
    last_notify: Option<LastNotifyState>,
) -> SummaryResponse {
    let mut latest_by_site: BTreeMap<String, SiteDailySnapshot> = BTreeMap::new();
    for (day, map) in history {
        if day.as_str() > today {
            continue;
        }
        for (sid, snap) in map {
            latest_by_site.insert(sid.clone(), snap.clone());
        }
    }

    let mut rows = Vec::new();
    let mut warnings = Vec::new();
    let mut total_uploaded = 0u64;
    let mut total_downloaded = 0u64;
    let mut total_seeding = 0u64;
    let mut total_seeding_size = 0u64;
    let mut today_upload_delta = 0u64;
    let mut today_download_delta = 0u64;
    let mut upload_approx_any = false;
    let mut download_approx_any = false;
    let mut seen_days: Vec<String> = Vec::new();

    for (sid, name) in active_site_ids {
        let Some(cur) = latest_by_site.get(sid) else {
            rows.push(SiteRowSummary {
                site_id: sid.clone(),
                name: name.clone(),
                updated_day: String::new(),
                prev_day: None,
                username: None,
                user_level: None,
                uploaded: None,
                downloaded: None,
                upload_delta: None,
                download_delta: None,
                upload_approximate: false,
                download_approximate: false,
                ratio: None,
                bonus: None,
                seeding: None,
                seeding_size: None,
                error: None,
            });
            continue;
        };
        if !cur.updated_day.is_empty() && !seen_days.contains(&cur.updated_day) {
            seen_days.push(cur.updated_day.clone());
        }
        total_uploaded = total_uploaded.saturating_add(cur.uploaded.unwrap_or(0));
        total_downloaded = total_downloaded.saturating_add(cur.downloaded.unwrap_or(0));
        total_seeding = total_seeding.saturating_add(u64::from(cur.seeding.unwrap_or(0)));
        total_seeding_size = total_seeding_size.saturating_add(cur.seeding_size.unwrap_or(0));

        let prev = if cur.error.is_none() {
            find_previous_snapshot(sid, &cur.updated_day, history)
        } else {
            None
        };
        let (up_delta, dl_delta, up_approx, dl_approx) = match prev {
            Some(p) => {
                let ud = compute_direction_delta(p.uploaded, cur.uploaded);
                let dd = compute_direction_delta(p.downloaded, cur.downloaded);
                let ua = pair_is_approximate(p.uploaded, cur.uploaded);
                let da = pair_is_approximate(p.downloaded, cur.downloaded);
                if ua {
                    let delta = ud.unwrap_or(0);
                    warnings.push(PrecisionWarning {
                        site_id: sid.clone(),
                        name: name.clone(),
                        field: "upload".to_string(),
                        prev_day: p.updated_day.clone(),
                        current_day: cur.updated_day.clone(),
                        delta_bytes: delta,
                        text: format!(
                            "{} 上传（{} → {}）：{}",
                            name,
                            p.updated_day,
                            cur.updated_day,
                            format_traffic(delta, true, true)
                        ),
                    });
                }
                if da {
                    let delta = dd.unwrap_or(0);
                    warnings.push(PrecisionWarning {
                        site_id: sid.clone(),
                        name: name.clone(),
                        field: "download".to_string(),
                        prev_day: p.updated_day.clone(),
                        current_day: cur.updated_day.clone(),
                        delta_bytes: delta,
                        text: format!(
                            "{} 下载（{} → {}）：{}",
                            name,
                            p.updated_day,
                            cur.updated_day,
                            format_traffic(delta, true, true)
                        ),
                    });
                }
                (ud, dd, ua, da)
            }
            None => (None, None, false, false),
        };
        if up_approx {
            upload_approx_any = true;
        }
        if dl_approx {
            download_approx_any = true;
        }
        today_upload_delta = today_upload_delta.saturating_add(up_delta.unwrap_or(0));
        today_download_delta = today_download_delta.saturating_add(dl_delta.unwrap_or(0));
        rows.push(SiteRowSummary {
            site_id: sid.clone(),
            name: name.clone(),
            updated_day: cur.updated_day.clone(),
            prev_day: prev.map(|p| p.updated_day.clone()),
            username: cur.username.clone(),
            user_level: cur.user_level.clone(),
            uploaded: cur.uploaded,
            downloaded: cur.downloaded,
            upload_delta: up_delta,
            download_delta: dl_delta,
            upload_approximate: up_approx,
            download_approximate: dl_approx,
            ratio: cur.ratio,
            bonus: cur.bonus,
            seeding: cur.seeding,
            seeding_size: cur.seeding_size,
            error: cur.error.clone(),
        });
    }

    rows.sort_by(|a, b| b.uploaded.unwrap_or(0).cmp(&a.uploaded.unwrap_or(0)).then_with(|| a.name.cmp(&b.name)));

    let data_date_label = match seen_days.as_slice() {
        [] => today.to_string(),
        [single] => single.clone(),
        _ => "各站点最近更新日".to_string(),
    };

    let mut trend = Vec::new();
    for offset in (0..7).rev() {
        if let Some(day) = add_days(today, -offset) {
            let mut up = 0u64;
            let mut dl = 0u64;
            if let Some(day_map) = history.get(&day) {
                for (sid, _) in active_site_ids {
                    if let Some(cur) = day_map.get(sid)
                        && cur.error.is_none()
                        && let Some(prev) = find_previous_snapshot(sid, &day, history)
                    {
                        up = up.saturating_add(compute_direction_delta(prev.uploaded, cur.uploaded).unwrap_or(0));
                        dl = dl.saturating_add(compute_direction_delta(prev.downloaded, cur.downloaded).unwrap_or(0));
                    }
                }
            }
            trend.push(TrendPoint {
                date: day,
                upload_delta: up,
                download_delta: dl,
            });
        }
    }

    SummaryResponse {
        today: today.to_string(),
        data_date_label,
        dashboard_type: cfg.dashboard_type.clone(),
        notify_type: cfg.notify_type.clone(),
        total_uploaded,
        total_downloaded,
        total_seeding,
        total_seeding_size,
        today_upload_delta,
        today_download_delta,
        upload_approximate: upload_approx_any,
        download_approximate: download_approx_any,
        precision_note: (!warnings.is_empty()).then(|| PRECISION_NOTE.to_string()),
        precision_warnings: warnings,
        sites: rows,
        trend,
        last_notify,
        notify_result: None,
    }
}

pub fn resolve_manual_notification(
    summary: &SummaryResponse,
    configured_notify_type: &str,
) -> Result<(&'static str, String, Option<String>), (&'static str, String)> {
    match configured_notify_type {
        "all" => build_notification_body(summary, "all")
            .map(|body| ("all", body, None))
            .ok_or_else(|| ("all", "暂无可推送的站点统计数据".to_string())),
        "inc" => build_notification_body(summary, "inc")
            .map(|body| ("inc", body, None))
            .ok_or_else(|| {
                (
                    "inc",
                    "今日尚无跨日增量可推送（需至少两天快照，或在设置中改选「总数据」）"
                        .to_string(),
                )
            }),
        _ => {
            if let Some(body) = build_notification_body(summary, "inc") {
                Ok(("inc", body, None))
            } else if let Some(body) = build_notification_body(summary, "all") {
                Ok((
                    "all",
                    body,
                    Some("今日尚无跨日增量，已推送全量统计通知".to_string()),
                ))
            } else {
                Err(("all", "暂无可推送的站点统计数据".to_string()))
            }
        }
    }
}

pub fn build_notification_body(summary: &SummaryResponse, notify_type: &str) -> Option<String> {
    if !matches!(notify_type, "inc" | "all") {
        return None;
    }
    let is_inc = notify_type == "inc";
    let mut site_blocks: Vec<(u64, String)> = Vec::new();
    let mut total_up = 0u64;
    let mut total_dl = 0u64;
    let mut any_up_approx = false;
    let mut any_dl_approx = false;

    for row in &summary.sites {
        let (up, dl) = if is_inc {
            if row.prev_day.is_none() {
                continue;
            }
            (row.upload_delta.unwrap_or(0), row.download_delta.unwrap_or(0))
        } else {
            (row.uploaded.unwrap_or(0), row.downloaded.unwrap_or(0))
        };
        let has_approx = row.upload_approximate || row.download_approximate;
        if up == 0 && dl == 0 && !has_approx {
            continue;
        }
        total_up = total_up.saturating_add(up);
        total_dl = total_dl.saturating_add(dl);
        any_up_approx |= row.upload_approximate;
        any_dl_approx |= row.download_approximate;
        let date_suffix = if !row.updated_day.is_empty() && row.updated_day != summary.today {
            format!("（{}）", row.updated_day)
        } else {
            String::new()
        };
        let block = format!(
            "【{}】{}\n上传量：{}\n下载量：{}\n————————————",
            row.name,
            date_suffix,
            format_traffic(up, row.upload_approximate, is_inc),
            format_traffic(dl, row.download_approximate, is_inc),
        );
        site_blocks.push((up, block));
    }

    if site_blocks.is_empty() {
        return None;
    }
    site_blocks.sort_by(|a, b| b.0.cmp(&a.0));
    let mut lines = Vec::with_capacity(site_blocks.len() + 2);
    lines.push(format!(
        "【汇总】\n总上传：{}\n总下载：{}\n————————————",
        format_traffic(total_up, any_up_approx, is_inc),
        format_traffic(total_dl, any_dl_approx, is_inc),
    ));
    for (_, block) in site_blocks {
        lines.push(block);
    }
    if any_up_approx || any_dl_approx {
        lines.push(PRECISION_NOTE.to_string());
    }
    Some(lines.join("\n"))
}

/// Pure `no_std` SHA-256 hex digest for notification deduplication.
pub fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (input.len() as u64) * 8;
    let mut buf = input.to_vec();
    buf.push(0x80);
    while (buf.len() % 64) != 56 {
        buf.push(0);
    }
    buf.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in buf.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h = [
            h[0].wrapping_add(a), h[1].wrapping_add(b), h[2].wrapping_add(c), h[3].wrapping_add(d),
            h[4].wrapping_add(e), h[5].wrapping_add(f), h[6].wrapping_add(g), h[7].wrapping_add(hh),
        ];
    }
    let mut out = String::with_capacity(64);
    for word in h {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_upload_download_delta_and_pb_quantization() {
        let mut history = BTreeMap::new();
        let mut d1 = BTreeMap::new();
        // Site A: zero download baseline must NOT block upload delta.
        d1.insert("a".into(), SiteDailySnapshot {
            site_id: "a".into(),
            name: "北洋园".into(),
            updated_day: "2026-12-24".into(),
            uploaded: Some(1000),
            downloaded: Some(0),
            ..Default::default()
        });
        // Site B: both readings on 0.001 PiB grid >= 1000 TiB -> approximate.
        let p0 = (1.200_f64 * 1024.0_f64.powi(5)).round() as u64;
        let p1 = (1.201_f64 * 1024.0_f64.powi(5)).round() as u64;
        d1.insert("b".into(), SiteDailySnapshot {
            site_id: "b".into(),
            name: "PB站".into(),
            updated_day: "2026-12-24".into(),
            uploaded: Some(p0),
            downloaded: Some(500),
            ..Default::default()
        });
        history.insert("2026-12-24".into(), d1);

        let mut d2 = BTreeMap::new();
        d2.insert("a".into(), SiteDailySnapshot {
            site_id: "a".into(),
            name: "北洋园".into(),
            updated_day: "2026-12-25".into(),
            uploaded: Some(2500),
            downloaded: Some(200),
            ..Default::default()
        });
        d2.insert("b".into(), SiteDailySnapshot {
            site_id: "b".into(),
            name: "PB站".into(),
            updated_day: "2026-12-25".into(),
            uploaded: Some(p1),
            downloaded: Some(600),
            ..Default::default()
        });
        history.insert("2026-12-25".into(), d2);

        let cfg = PluginConfig::default();
        let active = vec![("a".into(), "北洋园".into()), ("b".into(), "PB站".into())];
        let summary = build_summary("2026-12-25", &cfg, &active, &history, None);

        let a = summary.sites.iter().find(|s| s.site_id == "a").unwrap();
        assert_eq!(a.upload_delta, Some(1500));
        assert_eq!(a.download_delta, None);
        assert!(!a.upload_approximate);

        let b = summary.sites.iter().find(|s| s.site_id == "b").unwrap();
        assert!(b.upload_approximate);
        assert!(!b.download_approximate);
        assert!(summary.precision_note.is_some());
        assert_eq!(summary.precision_warnings.len(), 1);

        let note = build_notification_body(&summary, "inc").unwrap();
        assert!(note.contains("【汇总】"));
        assert!(note.contains("≈ "));
        assert!(note.contains("PB 舍入"));
    }

    #[test]
    fn date_math_and_sha256_match_known_vectors() {
        assert_eq!(date_from_epoch_ms(0, 0), "1970-01-01");
        assert_eq!(add_days("2024-02-28", 1).as_deref(), Some("2024-02-29"));
        assert_eq!(add_days("2026-12-25", -1).as_deref(), Some("2026-12-24"));
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn resolve_manual_notification_handles_day_one_and_explicit_modes() {
        let mut history = BTreeMap::new();
        let mut d1 = BTreeMap::new();
        d1.insert(
            "a".into(),
            SiteDailySnapshot {
                site_id: "a".into(),
                name: "测试站".into(),
                updated_day: "2026-12-25".into(),
                uploaded: Some(1024 * 1024),
                downloaded: Some(512 * 1024),
                ..Default::default()
            },
        );
        history.insert("2026-12-25".into(), d1);
        let cfg = PluginConfig::default();
        let active = vec![("a".into(), "测试站".into())];
        let day1 = build_summary("2026-12-25", &cfg, &active, &history, None);

        // Default ("") falls back to "all" on Day 1 with an informative note.
        let (mode, body, note) = resolve_manual_notification(&day1, "").unwrap();
        assert_eq!(mode, "all");
        assert!(body.contains("测试站"));
        assert!(note.is_some());

        // Explicit "inc" returns honest error on Day 1.
        let (err_mode, err_msg) = resolve_manual_notification(&day1, "inc").unwrap_err();
        assert_eq!(err_mode, "inc");
        assert!(err_msg.contains("增量"));

        // Explicit "all" returns "all" with no fallback note.
        let (all_mode, _, all_note) = resolve_manual_notification(&day1, "all").unwrap();
        assert_eq!(all_mode, "all");
        assert!(all_note.is_none());

        // Empty summary fails even under default mode.
        let empty = build_summary("2026-12-25", &cfg, &[], &BTreeMap::new(), None);
        assert!(resolve_manual_notification(&empty, "").is_err());

        // round_nearest guards non-finite and oversized floats without trapping.
        assert!(round_nearest(f64::NAN).is_nan());
        assert_eq!(round_nearest(f64::INFINITY), f64::INFINITY);
        assert_eq!(round_nearest(1e30), 1e30);
        assert_eq!(round_nearest(1.6), 2.0);
        assert_eq!(round_nearest(-1.6), -2.0);
    }
}
