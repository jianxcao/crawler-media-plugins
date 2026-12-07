use alloc::{format, string::String};
use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GateConfig {
    pub enforce_budget_on_all: bool,
    pub budget_bytes: Option<u64>,
    pub downloader_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateVerdict {
    Abstain,
    Reject(String),
}

#[derive(Default, Deserialize)]
struct RawGateConfig {
    enforce_budget_on_all: Option<bool>,
    budget_bytes: Option<i64>,
    downloader_id: Option<String>,
}

pub fn parse_gate_config(config_json: &str) -> Result<GateConfig, String> {
    let trimmed = config_json.trim();
    if trimmed.is_empty() {
        return Ok(GateConfig::default());
    }
    let raw: RawGateConfig =
        serde_json::from_str(trimmed).map_err(|err| format!("invalid boost config JSON: {err}"))?;
    let budget_bytes = raw
        .budget_bytes
        .and_then(|v| if v >= 0 { u64::try_from(v).ok() } else { None });
    let downloader_id = raw
        .downloader_id
        .map(|s| s.trim().into())
        .filter(|s: &String| !s.is_empty());
    Ok(GateConfig {
        enforce_budget_on_all: raw.enforce_budget_on_all.unwrap_or(false),
        budget_bytes,
        downloader_id,
    })
}

pub fn matches_configured_downloader(config: &GateConfig, downloader_id: &str) -> bool {
    match config.downloader_id.as_deref() {
        Some(configured) if !configured.is_empty() => configured == downloader_id.trim(),
        _ => true,
    }
}

pub fn evaluate_budget_gate(
    config: &GateConfig,
    used_bytes: u64,
    reserved_bytes: u64,
    retained_file_bytes: u64,
    downloader_id: &str,
) -> GateVerdict {
    if !config.enforce_budget_on_all {
        return GateVerdict::Abstain;
    }
    if !matches_configured_downloader(config, downloader_id) {
        return GateVerdict::Abstain;
    }
    let Some(budget) = config.budget_bytes else {
        return GateVerdict::Abstain;
    };
    let occupied = used_bytes
        .saturating_add(reserved_bytes)
        .saturating_add(retained_file_bytes);
    if occupied >= budget {
        let dl = if downloader_id.trim().is_empty() {
            "default"
        } else {
            downloader_id.trim()
        };
        GateVerdict::Reject(format!(
            "boost quota exceeded on downloader `{dl}`: occupied {occupied} bytes >= budget {budget} bytes"
        ))
    } else {
        GateVerdict::Abstain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abstains_when_enforce_flag_is_false_or_budget_missing() {
        let disabled = parse_gate_config(r#"{"enforce_budget_on_all":false,"budget_bytes":100}"#)
            .expect("parse");
        assert_eq!(
            evaluate_budget_gate(&disabled, 200, 0, 0, "dl-1"),
            GateVerdict::Abstain
        );

        let no_budget =
            parse_gate_config(r#"{"enforce_budget_on_all":true,"budget_bytes":null}"#).expect("parse");
        assert_eq!(
            evaluate_budget_gate(&no_budget, 200, 0, 0, "dl-1"),
            GateVerdict::Abstain
        );
    }

    #[test]
    fn rejects_at_or_above_budget_when_enforced() {
        let cfg = parse_gate_config(r#"{"enforce_budget_on_all":true,"budget_bytes":1000}"#)
            .expect("parse");
        match evaluate_budget_gate(&cfg, 600, 300, 100, "qb-1") {
            GateVerdict::Reject(reason) => {
                assert!(reason.contains("qb-1"));
                assert!(reason.contains("1000"));
            }
            GateVerdict::Abstain => panic!("expected reject at exact budget boundary"),
        }
    }

    #[test]
    fn abstains_below_budget_and_handles_saturation() {
        let cfg = parse_gate_config(r#"{"enforce_budget_on_all":true,"budget_bytes":1000}"#)
            .expect("parse");
        assert_eq!(
            evaluate_budget_gate(&cfg, 500, 300, 199, "qb-1"),
            GateVerdict::Abstain
        );

        let zero_cfg =
            parse_gate_config(r#"{"enforce_budget_on_all":true,"budget_bytes":0}"#).expect("parse");
        assert!(matches!(
            evaluate_budget_gate(&zero_cfg, u64::MAX, 10, 10, ""),
            GateVerdict::Reject(_)
        ));
    }

    #[test]
    fn configured_downloader_id_matches_target_and_abstains_unrelated() {
        let cfg = parse_gate_config(
            r#"{"enforce_budget_on_all":true,"budget_bytes":1000,"downloader_id":" qb-boost "}"#,
        )
        .expect("parse");
        assert_eq!(cfg.downloader_id.as_deref(), Some("qb-boost"));
        assert!(matches_configured_downloader(&cfg, "qb-boost"));
        assert!(matches_configured_downloader(&cfg, " qb-boost "));
        assert!(!matches_configured_downloader(&cfg, "qb-other"));
        assert!(!matches_configured_downloader(&cfg, ""));

        assert_eq!(
            evaluate_budget_gate(&cfg, 2000, 0, 0, "qb-other"),
            GateVerdict::Abstain
        );
        assert!(matches!(
            evaluate_budget_gate(&cfg, 2000, 0, 0, "qb-boost"),
            GateVerdict::Reject(_)
        ));
        assert_eq!(
            evaluate_budget_gate(&cfg, 500, 0, 0, "qb-boost"),
            GateVerdict::Abstain
        );
    }

    #[test]
    fn blank_or_missing_downloader_id_applies_to_any_downloader() {
        let blank_cfg = parse_gate_config(
            r#"{"enforce_budget_on_all":true,"budget_bytes":1000,"downloader_id":"   "}"#,
        )
        .expect("parse");
        assert_eq!(blank_cfg.downloader_id, None);
        assert!(matches_configured_downloader(&blank_cfg, "qb-any"));
        assert!(matches!(
            evaluate_budget_gate(&blank_cfg, 1000, 0, 0, "qb-any"),
            GateVerdict::Reject(_)
        ));
    }
}
