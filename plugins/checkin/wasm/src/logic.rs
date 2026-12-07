use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionKind {
    CheckIn,
    VerifySession,
}

impl ActionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CheckIn => "check-in",
            Self::VerifySession => "verify-session",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckinRunPlan {
    pub action: ActionKind,
    pub filter_sites: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteRecord {
    pub id: String,
    pub handle: String,
    pub name: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct SiteCheckinRecord {
    pub site_id: String,
    pub name: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct DailyRunSummary {
    pub task_id: String,
    pub action: String,
    pub ran_at_ms: u64,
    pub total_enabled: usize,
    pub targeted: usize,
    pub submitted: usize,
    pub failed: usize,
    pub operation_ids: Vec<String>,
    pub sites: Vec<SiteCheckinRecord>,
}

#[derive(Default, Deserialize)]
struct SiteFilterLayer {
    site_id: Option<String>,
    sites: Option<Vec<String>>,
    action: Option<String>,
}

pub fn canonical_site_ref(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed.strip_prefix("site:").unwrap_or(trimmed).trim()
}

fn collect_filter_refs(layer: &SiteFilterLayer) -> Vec<String> {
    if let Some(site_id) = &layer.site_id {
        let norm = canonical_site_ref(site_id);
        if !norm.is_empty() {
            return alloc::vec![norm.to_string()];
        }
    }
    let mut out = Vec::new();
    if let Some(sites) = &layer.sites {
        for site in sites {
            let norm = canonical_site_ref(site);
            if !norm.is_empty() && !out.iter().any(|existing| existing == norm) {
                out.push(norm.to_string());
            }
        }
    }
    out
}

pub fn resolve_run_plan(config_json: &str, input_json: &str) -> Result<CheckinRunPlan, String> {
    let config_layer: SiteFilterLayer = if config_json.trim().is_empty() {
        SiteFilterLayer::default()
    } else {
        serde_json::from_str(config_json).map_err(|err| format!("invalid config JSON: {err}"))?
    };

    let input_layer: SiteFilterLayer = if input_json.trim().is_empty() {
        SiteFilterLayer::default()
    } else {
        serde_json::from_str(input_json)
            .map_err(|err| format!("invalid task input JSON: {err}"))?
    };

    let action = match input_layer
        .action
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        None | Some("check-in") => ActionKind::CheckIn,
        Some("verify-session") => ActionKind::VerifySession,
        Some(other) => return Err(format!("unsupported checkin action `{other}`")),
    };

    let input_filter = collect_filter_refs(&input_layer);
    let filter_sites = if !input_filter.is_empty() {
        input_filter
    } else {
        collect_filter_refs(&config_layer)
    };

    Ok(CheckinRunPlan {
        action,
        filter_sites,
    })
}

pub fn select_target_sites(sites: &[SiteRecord], filter: &[String]) -> (usize, Vec<SiteRecord>) {
    let mut total_enabled = 0usize;
    let mut selected = Vec::new();

    for site in sites {
        if !site.enabled {
            continue;
        }
        total_enabled += 1;
        if filter.is_empty() {
            selected.push(site.clone());
            continue;
        }
        let id_norm = canonical_site_ref(&site.id);
        let handle_norm = canonical_site_ref(&site.handle);
        if filter.iter().any(|item| item == id_norm || item == handle_norm) {
            selected.push(site.clone());
        }
    }

    (total_enabled, selected)
}

pub fn build_idempotency_key(
    task_id: &str,
    job_id: &str,
    attempt: u32,
    site_id: &str,
    now_ms: u64,
) -> String {
    let job = job_id.trim();
    if job.is_empty() {
        format!("{task_id}:ts:{now_ms}:{attempt}:{site_id}")
    } else {
        format!("{task_id}:{job}:{attempt}:{site_id}")
    }
}

pub fn encode_daily_run_summary(summary: &DailyRunSummary) -> Result<String, String> {
    serde_json::to_string(summary).map_err(|err| format!("serialize summary failed: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_sites() -> Vec<SiteRecord> {
        alloc::vec![
            SiteRecord {
                id: "site-a".to_string(),
                handle: "site:site-a".to_string(),
                name: "AlphaPT".to_string(),
                enabled: true,
            },
            SiteRecord {
                id: "site-b".to_string(),
                handle: "site-b".to_string(),
                name: "BetaPT".to_string(),
                enabled: true,
            },
            SiteRecord {
                id: "site-c".to_string(),
                handle: "site:site-c".to_string(),
                name: "DisabledPT".to_string(),
                enabled: false,
            },
        ]
    }

    #[test]
    fn all_enabled_sites_targeted_when_filter_empty() {
        let plan = resolve_run_plan("{}", "").expect("plan");
        assert_eq!(plan.action, ActionKind::CheckIn);
        assert!(plan.filter_sites.is_empty());

        let (enabled, chosen) = select_target_sites(&sample_sites(), &plan.filter_sites);
        assert_eq!(enabled, 2);
        assert_eq!(chosen.len(), 2);
        assert_eq!(chosen[0].id, "site-a");
        assert_eq!(chosen[1].id, "site-b");
    }

    #[test]
    fn input_sites_override_config_filter_and_strip_prefix() {
        let cfg = r#"{"site_id":"site-a","sites":["site-b"]}"#;
        let inp = r#"{"sites":["site:site-b","site-c"]}"#;
        let plan = resolve_run_plan(cfg, inp).expect("plan");
        assert_eq!(plan.filter_sites, alloc::vec!["site-b", "site-c"]);

        let (enabled, chosen) = select_target_sites(&sample_sites(), &plan.filter_sites);
        assert_eq!(enabled, 2);
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].id, "site-b");
    }

    #[test]
    fn config_filter_used_when_input_has_no_targets() {
        let cfg = r#"{"interval_secs":86400,"site_id":"site:site-a"}"#;
        let plan = resolve_run_plan(cfg, r#"{"action":"verify-session"}"#).expect("plan");
        assert_eq!(plan.action, ActionKind::VerifySession);
        assert_eq!(plan.filter_sites, alloc::vec!["site-a"]);

        let (_, chosen) = select_target_sites(&sample_sites(), &plan.filter_sites);
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].name, "AlphaPT");
    }

    #[test]
    fn site_id_takes_exclusive_precedence_over_sites_in_same_layer() {
        let cfg = r#"{"site_id":"site:site-a","sites":["site-b","site-c"]}"#;
        let plan = resolve_run_plan(cfg, "{}").expect("plan");
        assert_eq!(plan.filter_sites, alloc::vec!["site-a"]);

        let (_, chosen) = select_target_sites(&sample_sites(), &plan.filter_sites);
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].id, "site-a");

        let inp = r#"{"site_id":"site-b","sites":["site-a"]}"#;
        let input_plan = resolve_run_plan(cfg, inp).expect("input plan");
        assert_eq!(input_plan.filter_sites, alloc::vec!["site-b"]);
    }

    #[test]
    fn empty_or_absent_site_id_falls_back_to_sites_list_or_all_sites() {
        let cfg_with_sites = r#"{"site_id":"  ","sites":["site:site-b"]}"#;
        let plan = resolve_run_plan(cfg_with_sites, "{}").expect("plan");
        assert_eq!(plan.filter_sites, alloc::vec!["site-b"]);

        let cfg_absent_site_id = r#"{"sites":["site-a","site-b"]}"#;
        let plan_list = resolve_run_plan(cfg_absent_site_id, "{}").expect("plan");
        assert_eq!(plan_list.filter_sites, alloc::vec!["site-a", "site-b"]);

        let cfg_empty_both = r#"{"site_id":"site: ","sites":[]}"#;
        let plan_all = resolve_run_plan(cfg_empty_both, "{}").expect("plan");
        assert!(plan_all.filter_sites.is_empty());

        let (enabled, chosen) = select_target_sites(&sample_sites(), &plan_all.filter_sites);
        assert_eq!(enabled, 2);
        assert_eq!(chosen.len(), 2);
    }

    #[test]
    fn unsupported_action_is_rejected() {
        let err = resolve_run_plan("{}", r#"{"action":"drop-db"}"#).expect_err("must fail");
        assert!(err.contains("unsupported checkin action"));
    }

    #[test]
    fn idempotency_key_handles_present_and_empty_job_id() {
        assert_eq!(
            build_idempotency_key("check-in", "job-9", 2, "site-a", 1234),
            "check-in:job-9:2:site-a"
        );
        assert_eq!(
            build_idempotency_key("check-in", " ", 1, "site-a", 9999),
            "check-in:ts:9999:1:site-a"
        );
    }

    #[test]
    fn daily_run_summary_serializes_expected_fields() {
        let summary = DailyRunSummary {
            task_id: "check-in".to_string(),
            action: "check-in".to_string(),
            ran_at_ms: 1700000000000,
            total_enabled: 2,
            targeted: 1,
            submitted: 1,
            failed: 0,
            operation_ids: alloc::vec!["op-1".to_string()],
            sites: alloc::vec![SiteCheckinRecord {
                site_id: "site-a".to_string(),
                name: "AlphaPT".to_string(),
                status: "submitted".to_string(),
                operation_id: Some("op-1".to_string()),
                error: None,
            }],
        };
        let json = encode_daily_run_summary(&summary).expect("encode");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(parsed["task_id"], "check-in");
        assert_eq!(parsed["submitted"], 1);
        assert_eq!(parsed["operation_ids"][0], "op-1");
        assert_eq!(parsed["sites"][0]["status"], "submitted");
        assert!(parsed["sites"][0].get("error").is_none());
    }
}
