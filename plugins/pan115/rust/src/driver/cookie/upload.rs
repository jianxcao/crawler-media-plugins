//! 115 Cookie upload (`ec115` initupload v4 + status 7 check + OSS Put/Multipart).

use std::path::Path;

use md5::{Digest as Md5Digest, Md5};
use sha1::Sha1;

use super::CookieDriver;
use super::appver::{MD5_SALT, current_app_ver};
use super::ec115::Ec115Cipher;
use crate::driver::oss::{
    DEFAULT_OSS_ENDPOINT, OssCredentials, OssUploadParams, upload_simple_or_multipart,
};
use crate::driver::{
    DriverError, UploadDigest, UploadOutcome, hash_file_range_sha1, json_state_ok, json_val_to_i64,
    json_val_to_string,
};

pub fn generate_signature(
    user_id: i64,
    user_key: &str,
    file_id_upper: &str,
    target: &str,
) -> String {
    let first = Sha1::digest(format!("{user_id}{file_id_upper}{target}0").as_bytes());
    let second = Sha1::digest(format!("{user_key}{}000000", hex::encode(first)).as_bytes());
    hex::encode_upper(second)
}

pub fn generate_upload_token(
    user_id: &str,
    file_id_upper: &str,
    timestamp: &str,
    file_size: &str,
    sign_key: &str,
    sign_val: &str,
    app_ver: &str,
) -> String {
    let uid_md5 = hex::encode(Md5::digest(user_id.as_bytes()));
    let raw = format!(
        "{MD5_SALT}{file_id_upper}{file_size}{sign_key}{sign_val}{user_id}{timestamp}{uid_md5}{app_ver}"
    );
    hex::encode(Md5::digest(raw.as_bytes()))
}

impl CookieDriver {
    pub(crate) async fn put_file(
        &self,
        parent_id: &str,
        file_path: &Path,
        file_name: &str,
        digest: UploadDigest,
        on_progress: &(dyn Fn(f64) + Send + Sync),
    ) -> Result<UploadOutcome, DriverError> {
        let init_json = self
            .prepare_upload(parent_id, file_path, file_name, &digest)
            .await?;
        let UploadDigest {
            file_size,
            sha1_upper,
            ..
        } = digest;
        let status = init_json.get("status").map(json_val_to_i64).unwrap_or(0);
        if status == 2 {
            on_progress(100.0);
            return Ok(UploadOutcome {
                file_id: init_json
                    .get("fileid")
                    .map(json_val_to_string)
                    .unwrap_or_default(),
                pick_code: init_json
                    .get("pickcode")
                    .map(json_val_to_string)
                    .unwrap_or_default(),
                name: file_name.to_string(),
                size: file_size,
                sha1: sha1_upper,
                rapid_hit: true,
            });
        }
        let bucket = init_json
            .get("bucket")
            .map(json_val_to_string)
            .unwrap_or_default();
        let object = init_json
            .get("object")
            .map(json_val_to_string)
            .unwrap_or_default();
        if bucket.is_empty() || object.is_empty() {
            return Err(DriverError::Api {
                code: status,
                message: "cookie initupload missing bucket/object".into(),
            });
        }
        let oss_creds = self.get_oss_token().await?;
        let cb_raw = init_json
            .pointer("/callback/callback")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cb_var = init_json
            .pointer("/callback/callback_var")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cb = upload_simple_or_multipart(
            &self.client,
            &oss_creds,
            &OssUploadParams {
                bucket,
                object,
                callback: cb_raw,
                callback_var: cb_var,
            },
            file_path,
            file_size,
            on_progress,
        )
        .await?;
        Ok(UploadOutcome {
            file_id: cb.file_id,
            pick_code: cb.pick_code,
            name: file_name.to_string(),
            size: file_size,
            sha1: sha1_upper,
            rapid_hit: false,
        })
    }

    async fn prepare_upload(
        &self,
        parent_id: &str,
        file_path: &Path,
        file_name: &str,
        digest: &UploadDigest,
    ) -> Result<serde_json::Value, DriverError> {
        let (user_id, user_key) = self.ensure_user_info().await?;
        let file_size = digest.file_size;
        let dir_id = if parent_id.trim().is_empty() {
            "0"
        } else {
            parent_id.trim()
        };
        let target = format!("U_1_{dir_id}");
        let app_ver = current_app_ver();
        let user_id_str = user_id.to_string();
        let size_str = file_size.to_string();
        let sig = generate_signature(user_id, &user_key, &digest.sha1_upper, &target);

        let ecdh = Ec115Cipher::new()?;
        let mut sign_key = String::new();
        let mut sign_val = String::new();

        let init_json: serde_json::Value = loop {
            let t_sec = chrono::Utc::now().timestamp();
            let t_str = t_sec.to_string();
            let k_ec = ecdh.encode_token(t_sec);
            let token = generate_upload_token(
                &user_id_str,
                &digest.sha1_upper,
                &t_str,
                &size_str,
                &sign_key,
                &sign_val,
                &app_ver,
            );
            let form_encoded = {
                let mut form = url::form_urlencoded::Serializer::new(String::new());
                form.append_pair("appid", "0")
                    .append_pair("appversion", &app_ver)
                    .append_pair("userid", &user_id_str)
                    .append_pair("filename", file_name)
                    .append_pair("filesize", &size_str)
                    .append_pair("fileid", &digest.sha1_upper)
                    .append_pair("target", &target)
                    .append_pair("sig", &sig)
                    .append_pair("topupload", "true")
                    .append_pair("t", &t_str)
                    .append_pair("token", &token);
                if !sign_key.is_empty() && !sign_val.is_empty() {
                    form.append_pair("sign_key", &sign_key)
                        .append_pair("sign_val", &sign_val);
                }
                form.finish()
            };
            let body = ecdh.encrypt(form_encoded.as_bytes())?;
            let resp = self
                .client
                .post(&self.endpoints.upload_init_url)
                .query(&[("k_ec", k_ec)])
                .header("Cookie", &self.cookie)
                .header("User-Agent", super::appver::browser_user_agent())
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(body)
                .send()
                .await?
                .error_for_status()?;
            let raw_bytes = resp.bytes().await?;
            let plain = ecdh.decrypt(&raw_bytes)?;
            let val: serde_json::Value = serde_json::from_slice(&plain)
                .map_err(|e| DriverError::Protocol(format!("invalid initupload JSON: {e}")))?;
            if val.get("status").map(json_val_to_i64).unwrap_or(0) == 7 {
                sign_key = val
                    .get("sign_key")
                    .map(json_val_to_string)
                    .unwrap_or_default();
                let check = val
                    .get("sign_check")
                    .map(json_val_to_string)
                    .unwrap_or_default();
                let (s, e) = check
                    .split_once('-')
                    .ok_or_else(|| DriverError::Protocol(format!("invalid sign_check: {check}")))?;
                let start = s.trim().parse::<u64>().unwrap_or(0);
                let end = e.trim().parse::<u64>().unwrap_or(0);
                sign_val = hash_file_range_sha1(file_path, start, end).await?;
                continue;
            }
            break val;
        };

        Ok(init_json)
    }

    async fn get_oss_token(&self) -> Result<OssCredentials, DriverError> {
        let json: serde_json::Value = self
            .client
            .get(&self.endpoints.oss_token_url)
            .header("Cookie", &self.cookie)
            .header("User-Agent", super::appver::browser_user_agent())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if json.get("StatusCode").and_then(|v| v.as_str()) != Some("200")
            && !json.get("state").is_some_and(json_state_ok)
        {
            return Err(DriverError::Protocol("invalid cookie OSS token".into()));
        }
        let src = if json.get("AccessKeyId").is_some() {
            &json
        } else {
            &json["data"]
        };
        Ok(OssCredentials {
            endpoint: DEFAULT_OSS_ENDPOINT.into(),
            access_key_id: src
                .get("AccessKeyId")
                .map(json_val_to_string)
                .unwrap_or_default(),
            access_key_secret: src
                .get("AccessKeySecret")
                .map(json_val_to_string)
                .unwrap_or_default(),
            security_token: src
                .get("SecurityToken")
                .map(json_val_to_string)
                .unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_and_upload_token_produce_expected_hex() {
        let sig = generate_signature(100, "ukey", "AABB", "U_1_0");
        assert_eq!(sig.len(), 40);
        let tok = generate_upload_token("100", "AABB", "1700", "1024", "", "", "35.6.0.3");
        assert_eq!(tok.len(), 32);
    }
}
