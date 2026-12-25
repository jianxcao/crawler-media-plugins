//! Pure Rust Aliyun OSS V1 HMAC-SHA1 signer and sequential multipart uploader.

use std::path::Path;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use hmac::{Hmac, Mac};
use reqwest::Client;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, DATE, HeaderMap, HeaderValue, USER_AGENT};
use sha1::Sha1;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::DriverError;

type HmacSha1 = Hmac<Sha1>;

pub const DEFAULT_OSS_ENDPOINT: &str = "cn-shenzhen.oss.aliyuncs.com";
pub const DEFAULT_OSS_UA: &str = "aliyun-sdk-android/2.9.1";
pub const SIMPLE_PUT_THRESHOLD: u64 = 10 * 1024 * 1024;
pub const DEFAULT_PART_SIZE: u64 = 4 * 1024 * 1024;
pub const MAX_OSS_PARTS: u64 = 10_000;
const PART_MAX_RETRIES: usize = 3;

#[derive(Clone, Debug)]
pub struct OssCredentials {
    pub endpoint: String,
    pub access_key_id: String,
    pub access_key_secret: String,
    pub security_token: String,
}

#[derive(Clone, Debug)]
pub struct OssUploadParams {
    pub bucket: String,
    pub object: String,
    pub callback: String,
    pub callback_var: String,
}

#[derive(Clone, Debug)]
pub struct OssCallbackResult {
    pub file_id: String,
    pub pick_code: String,
    pub sha1: String,
    pub size: u64,
}

pub fn oss_part_size(file_size: u64) -> u64 {
    if file_size <= DEFAULT_PART_SIZE * MAX_OSS_PARTS {
        DEFAULT_PART_SIZE
    } else {
        let min_part = file_size.div_ceil(MAX_OSS_PARTS);
        min_part.div_ceil(1024 * 1024) * (1024 * 1024)
    }
}

pub fn oss_sign_v1(
    secret: &str,
    method: &str,
    content_md5: &str,
    content_type: &str,
    date: &str,
    mut canonical_oss_headers: Vec<(&str, &str)>,
    canonical_resource: &str,
) -> String {
    canonical_oss_headers.sort_by(|a, b| a.0.cmp(b.0));
    let mut header_str = String::new();
    for (k, v) in canonical_oss_headers {
        header_str.push_str(&k.to_ascii_lowercase());
        header_str.push(':');
        header_str.push_str(v.trim());
        header_str.push('\n');
    }
    let string_to_sign = format!(
        "{method}\n{content_md5}\n{content_type}\n{date}\n{header_str}{canonical_resource}"
    );
    let mut mac = HmacSha1::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key size");
    mac.update(string_to_sign.as_bytes());
    BASE64.encode(mac.finalize().into_bytes())
}

fn rfc7231_now() -> String {
    chrono::Utc::now().format("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

fn endpoint_host(endpoint: &str) -> &str {
    endpoint
        .trim()
        .strip_prefix("https://")
        .or_else(|| endpoint.trim().strip_prefix("http://"))
        .unwrap_or(endpoint.trim())
        .trim_end_matches('/')
}

fn object_url(endpoint: &str, bucket: &str, object: &str, query: &str) -> String {
    let scheme = if endpoint.trim().starts_with("http://") {
        "http"
    } else {
        "https"
    };
    let host = endpoint_host(endpoint);
    let encoded_obj: String = object
        .split('/')
        .map(urlencoding_segment)
        .collect::<Vec<_>>()
        .join("/");
    if query.is_empty() {
        format!("{scheme}://{bucket}.{host}/{encoded_obj}")
    } else {
        format!("{scheme}://{bucket}.{host}/{encoded_obj}?{query}")
    }
}

fn urlencoding_segment(seg: &str) -> String {
    url::form_urlencoded::byte_serialize(seg.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

fn build_signed_headers(
    creds: &OssCredentials,
    method: &str,
    content_type: &str,
    extra_oss: &[(&str, &str)],
    canonical_resource: &str,
) -> Result<HeaderMap, DriverError> {
    let date = rfc7231_now();
    let mut oss_headers: Vec<(&str, &str)> = vec![("x-oss-security-token", &creds.security_token)];
    oss_headers.extend_from_slice(extra_oss);
    let sig = oss_sign_v1(
        &creds.access_key_secret,
        method,
        "",
        content_type,
        &date,
        oss_headers.clone(),
        canonical_resource,
    );
    let mut headers = HeaderMap::new();
    headers.insert(
        DATE,
        HeaderValue::from_str(&date).map_err(|e| DriverError::Protocol(e.to_string()))?,
    );
    headers.insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!("OSS {}:{}", creds.access_key_id, sig))
            .map_err(|e| DriverError::Protocol(e.to_string()))?,
    );
    headers.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_OSS_UA));
    if !content_type.is_empty() {
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_str(content_type)
                .map_err(|e| DriverError::Protocol(e.to_string()))?,
        );
    }
    for (k, v) in oss_headers {
        let name = reqwest::header::HeaderName::from_bytes(k.as_bytes())
            .map_err(|e| DriverError::Protocol(e.to_string()))?;
        let val = HeaderValue::from_str(v).map_err(|e| DriverError::Protocol(e.to_string()))?;
        headers.insert(name, val);
    }
    Ok(headers)
}

pub async fn upload_simple_or_multipart(
    client: &Client,
    creds: &OssCredentials,
    params: &OssUploadParams,
    file_path: &Path,
    file_size: u64,
    on_progress: &(dyn Fn(f64) + Send + Sync),
) -> Result<OssCallbackResult, DriverError> {
    if file_size <= SIMPLE_PUT_THRESHOLD {
        return put_object_simple(client, creds, params, file_path, file_size, on_progress).await;
    }
    upload_multipart_sequential(client, creds, params, file_path, file_size, on_progress).await
}

async fn put_object_simple(
    client: &Client,
    creds: &OssCredentials,
    params: &OssUploadParams,
    file_path: &Path,
    file_size: u64,
    on_progress: &(dyn Fn(f64) + Send + Sync),
) -> Result<OssCallbackResult, DriverError> {
    let bytes = tokio::fs::read(file_path).await?;
    let mut extra = Vec::new();
    let cb_b64 = BASE64.encode(params.callback.as_bytes());
    let cbv_b64 = BASE64.encode(params.callback_var.as_bytes());
    if !params.callback.is_empty() {
        extra.push(("x-oss-callback", cb_b64.as_str()));
    }
    if !params.callback_var.is_empty() {
        extra.push(("x-oss-callback-var", cbv_b64.as_str()));
    }
    let resource = format!("/{}/{}", params.bucket, params.object);
    let headers = build_signed_headers(creds, "PUT", "application/octet-stream", &extra, &resource)?;
    let url = object_url(&creds.endpoint, &params.bucket, &params.object, "");
    let resp = client.put(url).headers(headers).body(bytes).send().await?;
    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        return Err(DriverError::Api {
            code: status.as_u16() as i64,
            message: format!("OSS PutObject failed: {body}"),
        });
    }
    on_progress(100.0);
    parse_oss_callback(&body, file_size)
}

async fn upload_multipart_sequential(
    client: &Client,
    creds: &OssCredentials,
    params: &OssUploadParams,
    file_path: &Path,
    file_size: u64,
    on_progress: &(dyn Fn(f64) + Send + Sync),
) -> Result<OssCallbackResult, DriverError> {
    let init_resource = format!("/{}/{}?sequential=&uploads", params.bucket, params.object);
    let init_headers = build_signed_headers(creds, "POST", "", &[], &init_resource)?;
    let init_url = object_url(
        &creds.endpoint,
        &params.bucket,
        &params.object,
        "sequential=&uploads",
    );
    let init_resp = client.post(init_url).headers(init_headers).send().await?;
    let init_status = init_resp.status();
    let init_xml = init_resp.text().await?;
    if !init_status.is_success() {
        return Err(DriverError::Api {
            code: init_status.as_u16() as i64,
            message: format!("OSS InitiateMultipartUpload failed: {init_xml}"),
        });
    }
    let upload_id = extract_xml_tag(&init_xml, "UploadId")
        .ok_or_else(|| DriverError::Protocol(format!("missing UploadId in OSS response: {init_xml}")))?;

    let part_size = oss_part_size(file_size);
    let part_count = file_size.div_ceil(part_size);
    let mut etags: Vec<(u64, String)> = Vec::with_capacity(part_count as usize);
    let mut file = tokio::fs::File::open(file_path).await?;
    let mut uploaded = 0u64;

    for part_num in 1..=part_count {
        let offset = (part_num - 1) * part_size;
        let cur_len = part_size.min(file_size - offset);
        let mut buf = vec![0u8; cur_len as usize];
        file.seek(std::io::SeekFrom::Start(offset)).await?;
        file.read_exact(&mut buf).await?;

        let query = format!("partNumber={part_num}&uploadId={upload_id}");
        let resource = format!("/{}/{}?{query}", params.bucket, params.object);
        let url = object_url(&creds.endpoint, &params.bucket, &params.object, &query);

        let mut last_err = None;
        let mut etag_ok = None;
        for attempt in 0..PART_MAX_RETRIES {
            let headers =
                build_signed_headers(creds, "PUT", "application/octet-stream", &[], &resource)?;
            match client
                .put(&url)
                .headers(headers)
                .body(buf.clone())
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    let etag = resp
                        .headers()
                        .get("etag")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    etag_ok = Some(etag);
                    break;
                }
                Ok(resp) => {
                    let st = resp.status();
                    let txt = resp.text().await.unwrap_or_default();
                    last_err = Some(DriverError::Api {
                        code: st.as_u16() as i64,
                        message: format!("OSS UploadPart {part_num} HTTP {st}: {txt}"),
                    });
                }
                Err(e) => last_err = Some(DriverError::Http(e)),
            }
            if attempt + 1 < PART_MAX_RETRIES {
                tokio::time::sleep(Duration::from_secs((attempt + 1) as u64)).await;
            }
        }
        let etag = etag_ok.ok_or_else(|| {
            last_err.unwrap_or_else(|| DriverError::Protocol("OSS part upload failed".into()))
        })?;
        etags.push((part_num, etag));
        uploaded += cur_len;
        if file_size > 0 {
            on_progress((uploaded as f64 * 100.0 / file_size as f64).min(99.5));
        }
    }

    let mut xml = String::from("<CompleteMultipartUpload>");
    for (num, etag) in &etags {
        xml.push_str(&format!(
            "<Part><PartNumber>{num}</PartNumber><ETag>{etag}</ETag></Part>"
        ));
    }
    xml.push_str("</CompleteMultipartUpload>");

    let mut extra = Vec::new();
    let cb_b64 = BASE64.encode(params.callback.as_bytes());
    let cbv_b64 = BASE64.encode(params.callback_var.as_bytes());
    if !params.callback.is_empty() {
        extra.push(("x-oss-callback", cb_b64.as_str()));
    }
    if !params.callback_var.is_empty() {
        extra.push(("x-oss-callback-var", cbv_b64.as_str()));
    }
    let query = format!("uploadId={upload_id}");
    let resource = format!("/{}/{}?{query}", params.bucket, params.object);
    let headers = build_signed_headers(creds, "POST", "application/xml", &extra, &resource)?;
    let url = object_url(&creds.endpoint, &params.bucket, &params.object, &query);
    let resp = client.post(url).headers(headers).body(xml).send().await?;
    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        return Err(DriverError::Api {
            code: status.as_u16() as i64,
            message: format!("OSS CompleteMultipartUpload failed: {body}"),
        });
    }
    on_progress(100.0);
    parse_oss_callback(&body, file_size)
}

pub fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

pub fn parse_oss_callback(body: &str, fallback_size: u64) -> Result<OssCallbackResult, DriverError> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok(OssCallbackResult {
            file_id: String::new(),
            pick_code: String::new(),
            sha1: String::new(),
            size: fallback_size,
        });
    }
    let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        return Ok(OssCallbackResult {
            file_id: String::new(),
            pick_code: String::new(),
            sha1: String::new(),
            size: fallback_size,
        });
    };
    let data = val.get("data").unwrap_or(&val);
    Ok(OssCallbackResult {
        file_id: data
            .get("file_id")
            .map(super::json_val_to_string)
            .unwrap_or_default(),
        pick_code: data
            .get("pick_code")
            .map(super::json_val_to_string)
            .unwrap_or_default(),
        sha1: data
            .get("sha1")
            .map(super::json_val_to_string)
            .unwrap_or_default(),
        size: data
            .get("file_size")
            .map(|v| super::json_val_to_i64(v).max(0) as u64)
            .filter(|&s| s > 0)
            .unwrap_or(fallback_size),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oss_v1_signature_and_xml_and_callback_parse() {
        let sig = oss_sign_v1(
            "secret-key",
            "PUT",
            "",
            "application/octet-stream",
            "Thu, 01 Jan 2026 00:00:00 GMT",
            vec![("x-oss-security-token", "tok")],
            "/bucket/obj.mkv",
        );
        assert!(!sig.is_empty());
        assert_eq!(
            extract_xml_tag("<InitiateMultipartUploadResult><UploadId>UP123</UploadId></InitiateMultipartUploadResult>", "UploadId").as_deref(),
            Some("UP123")
        );
        let cb = parse_oss_callback(r#"{"state":true,"data":{"file_id":"99","pick_code":"pc9","sha1":"ABCD","file_size":"4096"}}"#, 0).unwrap();
        assert_eq!(cb.file_id, "99");
        assert_eq!(cb.pick_code, "pc9");
        assert_eq!(cb.size, 4096);
    }
}
