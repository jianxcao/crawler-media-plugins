//! 115 Open API PKCE QR authorization helpers.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use rand::RngCore;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::open_api::{OpenApiDriver, OpenTokenState};
use super::{DriverError, json_state_ok, json_val_to_i64, json_val_to_string};

#[derive(Clone, Debug, Serialize)]
pub struct OpenQrSession {
    pub uid: String,
    pub time: i64,
    pub sign: String,
    pub qrcode: String,
    pub verifier: String,
}

impl OpenApiDriver {
    pub async fn start_pkce_qr(&self) -> Result<OpenQrSession, DriverError> {
        let mut raw = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut raw);
        let verifier = hex::encode(raw);
        let challenge = generate_code_challenge(&verifier);
        let url = format!("{}/open/authDeviceCode", self.endpoints.passport_base);
        let json: serde_json::Value = self
            .client
            .post(url)
            .form(&[
                ("client_id", self.app_id.as_str()),
                ("code_challenge", challenge.as_str()),
                ("code_challenge_method", "sha256"),
            ])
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
                    .and_then(|v| v.as_str())
                    .unwrap_or("authDeviceCode failed")
                    .to_string(),
            });
        }
        let d = &json["data"];
        Ok(OpenQrSession {
            uid: d.get("uid").map(json_val_to_string).unwrap_or_default(),
            time: d.get("time").map(json_val_to_i64).unwrap_or(0),
            sign: d.get("sign").map(json_val_to_string).unwrap_or_default(),
            qrcode: d.get("qrcode").map(json_val_to_string).unwrap_or_default(),
            verifier,
        })
    }

    pub async fn poll_qr_status(
        &self,
        uid: &str,
        time: i64,
        sign: &str,
    ) -> Result<(i32, String), DriverError> {
        let url = format!("{}/get/status/", self.endpoints.qrcode_base);
        let resp = match self
            .client
            .get(url)
            .query(&[("uid", uid), ("time", &time.to_string()), ("sign", sign)])
            .timeout(Duration::from_secs(12))
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) if e.is_timeout() => {
                return Ok((0, "等待扫码中".into()));
            }
            Err(e) => return Err(DriverError::Http(e)),
        };
        let json: serde_json::Value = resp.error_for_status()?.json().await?;
        let status = json.pointer("/data/status").map(json_val_to_i64).unwrap_or(0) as i32;
        let msg = json
            .pointer("/data/msg")
            .or_else(|| json.get("msg"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        Ok((status, msg))
    }

    pub async fn exchange_device_code(
        &self,
        uid: &str,
        verifier: &str,
    ) -> Result<OpenTokenState, DriverError> {
        let url = format!("{}/open/deviceCodeToToken", self.endpoints.passport_base);
        let json: serde_json::Value = self
            .client
            .post(url)
            .form(&[("uid", uid), ("code_verifier", verifier)])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: "deviceCodeToToken failed".into(),
            });
        }
        let d = &json["data"];
        let expires_in = d.get("expires_in").map(json_val_to_i64).unwrap_or(7200);
        let next = OpenTokenState {
            access_token: d.get("access_token").map(json_val_to_string).unwrap_or_default(),
            refresh_token: d.get("refresh_token").map(json_val_to_string).unwrap_or_default(),
            expires_at: chrono::Utc::now().timestamp() + expires_in,
        };
        self.set_tokens(next.clone()).await;
        Ok(next)
    }
}

/// Match `pan-302/drivers/115_open/utils.go::GenerateCodeChallenge`: standard Base64(SHA-256(verifier)).
pub fn generate_code_challenge(verifier: &str) -> String {
    STANDARD.encode(Sha256::digest(verifier.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_challenge_uses_standard_base64_sha256() {
        let verifier = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let expected = STANDARD.encode(Sha256::digest(verifier.as_bytes()));
        assert_eq!(generate_code_challenge(verifier), expected);
        assert!(expected.ends_with('='));
    }
}
