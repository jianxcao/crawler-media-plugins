//! 115 Life Events API (`calendar/setoption` + `behavior/detail`).

use super::CookieDriver;
use crate::driver::{
    DriverError, LifeEventPage, RawLifeEvent, json_state_ok, json_val_to_i64, json_val_to_string,
};

pub const LIFE_EVENT_UPLOAD_FILE: i32 = 2;
pub const LIFE_EVENT_MOVE_FILE: i32 = 6;
pub const LIFE_EVENT_RECEIVE_FILES: i32 = 14;
pub const LIFE_EVENT_NEW_FOLDER: i32 = 17;
pub const LIFE_EVENT_COPY_FOLDER: i32 = 18;
pub const LIFE_EVENT_FOLDER_RENAME: i32 = 20;
pub const LIFE_EVENT_DELETE_FILE: i32 = 22;
pub const LIFE_EVENT_COPY_FILE: i32 = 23;
pub const LIFE_EVENT_FILE_RENAME: i32 = 24;

impl CookieDriver {
    pub async fn enable_life_events(&self, app: &str) -> Result<(), DriverError> {
        let app = normalize_app(app);
        let url = format!(
            "{}/api/1.0/{app}/1.0/calendar/setoption",
            self.endpoints.life_base
        );
        let json: serde_json::Value = self
            .client
            .post(url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", super::appver::browser_user_agent())
            .form(&[("open_life", "1"), ("locus", "1")])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("errno").map(json_val_to_i64).unwrap_or(-1),
                message: json
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("enable life events failed")
                    .to_string(),
            });
        }
        Ok(())
    }

    pub async fn fetch_life_event_page(
        &self,
        app: &str,
        limit: usize,
        offset: usize,
    ) -> Result<LifeEventPage, DriverError> {
        let app = normalize_app(app);
        let limit = limit.clamp(32, 1000);
        let endpoint = if app == "web" {
            format!("{}/behavior/detail", self.endpoints.webapi_base)
        } else {
            format!("{}/{app}/behavior/detail", self.endpoints.proapi_base)
        };
        let json: serde_json::Value = self
            .client
            .get(endpoint)
            .header("Cookie", &self.cookie)
            .header("User-Agent", super::appver::browser_user_agent())
            .query(&[
                ("type", ""),
                ("limit", &limit.to_string()),
                ("offset", &offset.to_string()),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        parse_life_event_page(&json, offset, limit)
    }
}

pub fn parse_life_event_page(
    json: &serde_json::Value,
    offset: usize,
    limit: usize,
) -> Result<LifeEventPage, DriverError> {
    if !json.get("state").is_some_and(json_state_ok) {
        return Err(DriverError::Api {
            code: json.get("errno").map(json_val_to_i64).unwrap_or(-1),
            message: json
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("behavior/detail failed")
                .to_string(),
        });
    }
    let data = &json["data"];
    let raw_list = data
        .get("list")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut events = Vec::with_capacity(raw_list.len());
    for item in raw_list {
        let id = item.get("id").map(json_val_to_i64).unwrap_or(0);
        if id <= 0 {
            continue;
        }
        events.push(RawLifeEvent {
            id,
            event_type: item.get("type").map(json_val_to_i64).unwrap_or(0) as i32,
            file_id: item.get("file_id").map(json_val_to_string).unwrap_or_default(),
            parent_id: item.get("parent_id").map(json_val_to_string).unwrap_or_default(),
            file_name: item
                .get("file_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            update_time: item.get("update_time").map(json_val_to_i64).unwrap_or(0),
            pick_code: item
                .get("pick_code")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            date: item
                .get("date")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        });
    }
    let next_offset = offset + raw_list.len();
    let has_more = data.get("next_page").map(json_val_to_i64).unwrap_or(0) != 0
        || raw_list.len() >= limit;
    Ok(LifeEventPage {
        events,
        has_more,
        next_offset,
    })
}

fn normalize_app(app: &str) -> String {
    let trimmed = app.trim();
    if trimmed.is_empty() {
        "web".into()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn life_events_tolerates_mixed_string_and_number_json_fields() {
        let raw = serde_json::json!({
            "state": 1,
            "data": {
                "next_page": "1",
                "list": [
                    { "id": "1001", "type": 2, "file_id": 8888, "parent_id": "0", "file_name": "a.mkv", "update_time": 1700, "pick_code": "pc1" },
                    { "id": 0, "type": 2, "file_id": "bad" }
                ]
            }
        });
        let page = parse_life_event_page(&raw, 0, 32).unwrap();
        assert_eq!(page.events.len(), 1);
        assert_eq!(page.events[0].id, 1001);
        assert_eq!(page.events[0].file_id, "8888");
        assert!(page.has_more);
        assert_eq!(page.next_offset, 2);
    }
}
