use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use serde_json::Value;

pub fn normalize_override_json(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok("{}".to_string());
    }
    let value: Value =
        serde_json::from_str(trimmed).map_err(|err| format!("invalid override JSON: {err}"))?;
    if !value.is_object() {
        return Err("task override input must be a JSON object".to_string());
    }
    Ok(trimmed.to_string())
}

pub fn extract_operation_ids(summary_json: &str) -> Vec<String> {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(summary_json) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    if let Some(Value::Array(arr)) = map.get("operation_ids") {
        for item in arr {
            if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty())
                && !ids.iter().any(|existing| existing == s)
            {
                ids.push(s.to_string());
            }
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_input_normalizes_to_empty_object() {
        assert_eq!(normalize_override_json("").expect("empty"), "{}");
        assert_eq!(normalize_override_json("   \n ").expect("ws"), "{}");
    }

    #[test]
    fn valid_object_override_passes_through() {
        let raw = r#"{"dry_run":false,"max_adds_per_round":5}"#;
        assert_eq!(normalize_override_json(raw).expect("valid"), raw);
    }

    #[test]
    fn non_object_or_malformed_input_fails() {
        assert!(normalize_override_json("[1,2,3]").is_err());
        assert!(normalize_override_json("{bad").is_err());
    }

    #[test]
    fn extracts_deduplicated_operation_ids() {
        let json = r#"{"added":2,"operation_ids":["op-1"," ","op-2","op-1"]}"#;
        assert_eq!(
            extract_operation_ids(json),
            alloc::vec!["op-1".to_string(), "op-2".to_string()]
        );
        assert!(extract_operation_ids("{}").is_empty());
    }
}
