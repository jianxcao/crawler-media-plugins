//! Use the durable upload intent's digest for both rapid and OSS uploads.
use super::OpenApiDriver;
use crate::driver::oss::{OssCredentials, OssUploadParams, upload_simple_or_multipart};
use crate::driver::{
    DriverError, UploadDigest, UploadOutcome, hash_file_range_sha1, json_state_ok, json_val_to_i64,
    json_val_to_string,
};
use std::path::Path;

impl OpenApiDriver {
    pub(crate) async fn put_file(
        &self,
        parent_id: &str,
        file_path: &Path,
        file_name: &str,
        digest: UploadDigest,
        on_progress: &(dyn Fn(f64) + Send + Sync),
    ) -> Result<UploadOutcome, DriverError> {
        let token = self.ensure_access_token().await?;
        let (init_json, status) = self
            .prepare_upload(&token, parent_id, file_path, file_name, &digest)
            .await?;
        let UploadDigest {
            file_size,
            sha1_upper,
            ..
        } = digest;
        let d = &init_json["data"];
        if status == 2 {
            on_progress(100.0);
            return Ok(UploadOutcome {
                file_id: d.get("file_id").map(json_val_to_string).unwrap_or_default(),
                pick_code: d
                    .get("pick_code")
                    .map(json_val_to_string)
                    .unwrap_or_default(),
                name: file_name.to_string(),
                size: file_size,
                sha1: sha1_upper,
                rapid_hit: true,
            });
        }
        let bucket = d.get("bucket").map(json_val_to_string).unwrap_or_default();
        let object = d.get("object").map(json_val_to_string).unwrap_or_default();
        if bucket.is_empty() || object.is_empty() {
            return Err(DriverError::Api {
                code: status,
                message: format!("open upload init missing bucket/object (status={status})"),
            });
        }
        let oss_creds = self.get_upload_token(&token).await?;
        let cb_raw = d
            .pointer("/callback/callback")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cb_var = d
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
            file_id: if cb.file_id.is_empty() {
                d.get("file_id").map(json_val_to_string).unwrap_or_default()
            } else {
                cb.file_id
            },
            pick_code: if cb.pick_code.is_empty() {
                d.get("pick_code")
                    .map(json_val_to_string)
                    .unwrap_or_default()
            } else {
                cb.pick_code
            },
            name: file_name.to_string(),
            size: file_size,
            sha1: sha1_upper,
            rapid_hit: false,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn upload_init(
        &self,
        token: &str,
        file_name: &str,
        file_size: u64,
        target: &str,
        file_id: &str,
        pre_id: &str,
        sign_key: &str,
        sign_val: &str,
    ) -> Result<serde_json::Value, DriverError> {
        let url = format!("{}/open/upload/init", self.endpoints.proapi_base);
        let size_str = file_size.to_string();
        let mut form = vec![
            ("file_name", file_name),
            ("file_size", size_str.as_str()),
            ("target", target),
            ("fileid", file_id),
            ("preid", pre_id),
        ];
        if !sign_key.is_empty() && !sign_val.is_empty() {
            form.push(("sign_key", sign_key));
            form.push(("sign_val", sign_val));
        }
        let json: serde_json::Value = self
            .client
            .post(url)
            .bearer_auth(token)
            .form(&form)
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
                    .unwrap_or("open upload init failed")
                    .to_string(),
            });
        }
        Ok(json)
    }

    async fn get_upload_token(&self, token: &str) -> Result<OssCredentials, DriverError> {
        let url = format!("{}/open/upload/get_token", self.endpoints.proapi_base);
        let json: serde_json::Value = self
            .client
            .get(url)
            .bearer_auth(token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if !json.get("state").is_some_and(json_state_ok) {
            return Err(DriverError::Api {
                code: json.get("code").map(json_val_to_i64).unwrap_or(-1),
                message: "open upload/get_token failed".into(),
            });
        }
        let d = &json["data"];
        Ok(OssCredentials {
            endpoint: d
                .get("endpoint")
                .map(json_val_to_string)
                .unwrap_or_default(),
            access_key_id: d
                .get("AccessKeyId")
                .map(json_val_to_string)
                .unwrap_or_default(),
            access_key_secret: d
                .get("AccessKeySecret")
                .map(json_val_to_string)
                .unwrap_or_default(),
            security_token: d
                .get("SecurityToken")
                .map(json_val_to_string)
                .unwrap_or_default(),
        })
    }

    async fn prepare_upload(
        &self,
        token: &str,
        parent_id: &str,
        file_path: &Path,
        file_name: &str,
        digest: &UploadDigest,
    ) -> Result<(serde_json::Value, i64), DriverError> {
        let file_size = digest.file_size;
        let target = if parent_id.trim().is_empty() {
            "U_1_0".to_string()
        } else if parent_id.starts_with("U_") {
            parent_id.to_string()
        } else {
            format!("U_1_{}", parent_id.trim())
        };
        let mut init_json = self
            .upload_init(
                token,
                file_name,
                file_size,
                &target,
                &digest.sha1_upper,
                &digest.pre_hash,
                "",
                "",
            )
            .await?;
        let mut status = init_json
            .pointer("/data/status")
            .map(json_val_to_i64)
            .unwrap_or(0);
        if matches!(status, 6..=8) {
            let sign_key = init_json
                .pointer("/data/sign_key")
                .map(json_val_to_string)
                .unwrap_or_default();
            let sign_check = init_json
                .pointer("/data/sign_check")
                .map(json_val_to_string)
                .unwrap_or_default();
            if let Some((s, e)) = sign_check.split_once('-') {
                let start = s.trim().parse::<u64>().unwrap_or(0);
                let end = e.trim().parse::<u64>().unwrap_or(0);
                let sign_val = hash_file_range_sha1(file_path, start, end).await?;
                init_json = self
                    .upload_init(
                        token,
                        file_name,
                        file_size,
                        &target,
                        &digest.sha1_upper,
                        &digest.pre_hash,
                        &sign_key,
                        &sign_val,
                    )
                    .await?;
                status = init_json
                    .pointer("/data/status")
                    .map(json_val_to_i64)
                    .unwrap_or(0);
            }
        }
        Ok((init_json, status))
    }
}
