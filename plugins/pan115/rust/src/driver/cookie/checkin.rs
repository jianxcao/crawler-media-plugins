//! 115 Cookie daily points check-in (`proapi.115.com/android/2.0/user/points_sign`).

use sha1::{Digest, Sha1};

use super::CookieDriver;
use crate::driver::{CheckInOutcome, DriverError, json_state_ok, json_val_to_i64};

pub const DEFAULT_CHECKIN_URL: &str = "https://proapi.115.com/android/2.0/user/points_sign";

pub fn compute_checkin_token(user_id: i64, unix_sec: i64) -> String {
    let raw = format!("{user_id}-Points_Sign@#115-{unix_sec}");
    let digest = Sha1::digest(raw.as_bytes());
    hex::encode(digest)
}

impl CookieDriver {
    pub async fn get_check_points_sign(&self) -> Result<bool, DriverError> {
        let _ = self.ensure_user_info().await?;
        let url = self.endpoints.checkin_url.clone();
        let json: serde_json::Value = self
            .client
            .get(&url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", super::appver::browser_user_agent())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: json
                    .get("message")
                    .or_else(|| json.get("error"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("query points_sign failed")
                    .to_string(),
            });
        }
        let is_signed = json
            .pointer("/data/is_sign_today")
            .map(json_val_to_i64)
            .unwrap_or(0);
        Ok(is_signed == 1)
    }

    pub async fn run_checkin(&self) -> Result<CheckInOutcome, DriverError> {
        if self.get_check_points_sign().await? {
            return Ok(CheckInOutcome {
                already_signed: true,
                signed: false,
                message: "今日已签到".into(),
            });
        }
        let (user_id, _) = self.ensure_user_info().await?;
        let unix_sec = chrono::Utc::now().timestamp();
        let token = compute_checkin_token(user_id, unix_sec);
        let url = self.endpoints.checkin_url.clone();
        let json: serde_json::Value = self
            .client
            .post(&url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", super::appver::browser_user_agent())
            .form(&[("token", token), ("token_time", unix_sec.to_string())])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let ok = json.get("state").is_some_and(json_state_ok);
        let code = json.get("code").map(json_val_to_i64).unwrap_or(-1);
        if ok && code == 0 {
            return Ok(CheckInOutcome {
                already_signed: false,
                signed: true,
                message: "签到成功".into(),
            });
        }
        Err(DriverError::Api {
            code,
            message: json
                .get("message")
                .or_else(|| json.get("msg"))
                .and_then(|v| v.as_str())
                .unwrap_or("签到失败（请确认使用移动端/Android/TV Cookie）")
                .to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkin_token_matches_sha1_formula() {
        let tok = compute_checkin_token(123456, 1_700_000_000);
        let expected = hex::encode(Sha1::digest(b"123456-Points_Sign@#115-1700000000"));
        assert_eq!(tok, expected);
        assert_eq!(tok.len(), 40);
    }
}
