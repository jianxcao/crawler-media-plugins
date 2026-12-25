//! 115 Cookie QR code login client (all 17 app targets).

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::driver::{DriverError, json_state_ok};

const DEFAULT_QRCODE_BASE: &str = "https://qrcodeapi.115.com";
const DEFAULT_PASSPORT_BASE: &str = "https://passportapi.115.com";

#[derive(Clone, Debug, Serialize)]
pub struct QrCodeAppOption {
    pub app: &'static str,
    pub label: &'static str,
}

pub const QRCODE_APPS: &[QrCodeAppOption] = &[
    QrCodeAppOption { app: "web", label: "网页版" },
    QrCodeAppOption { app: "android", label: "115生活(Android端)" },
    QrCodeAppOption { app: "115android", label: "115(Android端)" },
    QrCodeAppOption { app: "ios", label: "115生活(iOS端)" },
    QrCodeAppOption { app: "115ipad", label: "115(iPad端)" },
    QrCodeAppOption { app: "tv", label: "115网盘(Android电视端)" },
    QrCodeAppOption { app: "alipaymini", label: "115生活(支付宝小程序)" },
    QrCodeAppOption { app: "wechatmini", label: "115生活(微信小程序)" },
    QrCodeAppOption { app: "qandroid", label: "115管理(Android端)" },
    QrCodeAppOption { app: "115ios", label: "115(iOS端)" },
    QrCodeAppOption { app: "harmony", label: "115生活(鸿蒙端)" },
    QrCodeAppOption { app: "ipad", label: "115生活(iPad端)" },
    QrCodeAppOption { app: "qios", label: "115管理(iOS端)" },
    QrCodeAppOption { app: "qipad", label: "115管理(iPad端)" },
    QrCodeAppOption { app: "linux", label: "115网盘(Linux端)" },
    QrCodeAppOption { app: "mac", label: "115网盘(macOS端)" },
    QrCodeAppOption { app: "windows", label: "115网盘(Windows端)" },
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QrCodeToken {
    pub app: String,
    pub uid: String,
    pub time: i64,
    pub sign: String,
    pub qrcode: String,
    pub qrcode_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QrCodeStatus {
    pub status: i32,
    pub msg: String,
}

pub struct QrCodeAuthClient {
    client: Client,
    qrcode_base: String,
    passport_base: String,
}

impl QrCodeAuthClient {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            qrcode_base: DEFAULT_QRCODE_BASE.into(),
            passport_base: DEFAULT_PASSPORT_BASE.into(),
        }
    }

    pub async fn start(&self, app: &str) -> Result<QrCodeToken, DriverError> {
        if !QRCODE_APPS.iter().any(|opt| opt.app == app) {
            return Err(DriverError::Protocol(format!("unsupported qr app: {app}")));
        }
        let endpoint = format!("{}/api/1.0/{app}/1.0/token/", self.qrcode_base);
        let resp: serde_json::Value = self
            .client
            .get(endpoint)
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(10))
            .send()
            .await?
            .json()
            .await?;
        if !resp.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: resp.get("code").and_then(|v| v.as_i64()).unwrap_or(-1),
                message: resp
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("start qr failed")
                    .to_string(),
            });
        }
        let data = &resp["data"];
        let uid = data.get("uid").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let sign = data.get("sign").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let time = data.get("time").and_then(|v| v.as_i64()).unwrap_or(0);
        let qrcode = data.get("qrcode").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if uid.is_empty() || sign.is_empty() {
            return Err(DriverError::Protocol("empty uid/sign in qr response".into()));
        }
        let qrcode_url = format!("{}/api/1.0/web/1.0/qrcode?qrfrom=1&client=0&uid={uid}", self.qrcode_base);
        Ok(QrCodeToken {
            app: app.to_string(),
            uid,
            time,
            sign,
            qrcode,
            qrcode_url,
        })
    }

    pub async fn status(&self, uid: &str, time: i64, sign: &str) -> Result<QrCodeStatus, DriverError> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let resp = self
            .client
            .get(format!("{}/get/status/", self.qrcode_base))
            .query(&[
                ("uid", uid),
                ("time", &time.to_string()),
                ("sign", sign),
                ("_", &now_ms.to_string()),
            ])
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(12))
            .send()
            .await;
        let resp = match resp {
            Ok(r) => r,
            Err(e) if e.is_timeout() => {
                return Ok(QrCodeStatus {
                    status: 0,
                    msg: "等待扫码中".into(),
                });
            }
            Err(e) => return Err(DriverError::Http(e)),
        };
        let json: serde_json::Value = resp.json().await?;
        let status = json
            .pointer("/data/status")
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as i32;
        let msg = json
            .pointer("/data/msg")
            .or_else(|| json.get("msg"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        Ok(QrCodeStatus { status, msg })
    }

    pub async fn exchange(&self, app: &str, uid: &str) -> Result<String, DriverError> {
        if !QRCODE_APPS.iter().any(|opt| opt.app == app) {
            return Err(DriverError::Protocol(format!("unsupported qr app: {app}")));
        }
        let endpoint = format!("{}/app/1.0/{app}/1.0/login/qrcode/", self.passport_base);
        let json: serde_json::Value = self
            .client
            .post(endpoint)
            .form(&[("account", uid), ("app", app)])
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(10))
            .send()
            .await?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").and_then(|v| v.as_i64()).unwrap_or(-1),
                message: json
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("exchange qr cookie failed")
                    .to_string(),
            });
        }
        let map: BTreeMap<String, String> = json
            .pointer("/data/cookie")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        if map.is_empty() {
            return Err(DriverError::Protocol("empty cookie map in exchange response".into()));
        }
        let joined = map
            .into_iter()
            .filter(|(k, v)| !k.trim().is_empty() && !v.trim().is_empty())
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ");
        Ok(joined)
    }
}
