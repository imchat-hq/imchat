//! S3 兼容对象存储（MinIO）客户端：预签名直传 / 直下 + 服务端校验
//!
//! 只实现文件服务需要的四个动作，不引入 AWS SDK（避免巨大的传递依赖）：
//! - `presign_put`：单对象直传 URL（客户端直连对象存储，文件流不过业务服务）
//! - `presign_get`：下载直链（支持 Range，由对象存储原生实现）
//! - `head`：秒传判定与大小校验
//! - `put_file`：服务端中转上传（分片会话合并后的落存储，阶段二换 Multipart 后废弃）
//!
//! 签名使用 SigV4 查询串签名（`X-Amz-Signature`），只签 `host` 头，
//! 载荷用 `UNSIGNED-PAYLOAD`，与 S3/MinIO 的 presigned URL 规范一致。
//! 访问方式固定为路径风格（`/bucket/key`），与 MinIO 默认部署匹配。

use crate::store::object_key;
use chrono::Utc;
use hmac::{Hmac, Mac};
use protocol::error::ErrorCode;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::Duration;

type HmacSha256 = Hmac<Sha256>;

pub struct S3Store {
    /// 去掉尾部斜杠的服务地址，如 `http://minio:9000`
    endpoint: String,
    /// 签名用 Host 头（含端口，不含协议）
    host: String,
    region: String,
    bucket: String,
    access_key: String,
    secret_key: String,
    presign_ttl: Duration,
    http: reqwest::Client,
}

impl S3Store {
    pub fn new(cfg: &common::config::S3Config) -> anyhow::Result<Self> {
        if !cfg.is_configured() {
            anyhow::bail!("storage.s3 配置不完整（endpoint/bucket/access_key/secret_key）");
        }
        if !cfg.force_path_style {
            anyhow::bail!("暂只支持路径风格访问（force_path_style = true）");
        }
        let endpoint = cfg.endpoint.trim_end_matches('/').to_string();
        let host = endpoint
            .split_once("://")
            .map(|(_, rest)| rest)
            .unwrap_or(&endpoint)
            .split('/')
            .next()
            .unwrap_or_default()
            .to_string();
        if host.is_empty() {
            anyhow::bail!("storage.s3.endpoint 非法：{endpoint}");
        }
        Ok(Self {
            endpoint,
            host,
            region: cfg.region.clone(),
            bucket: cfg.bucket.clone(),
            access_key: cfg.access_key.clone(),
            secret_key: cfg.secret_key.clone(),
            presign_ttl: Duration::from_secs(cfg.presign_ttl_secs.clamp(30, 604_800)),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .build()?,
        })
    }

    pub fn presign_ttl(&self) -> Duration {
        self.presign_ttl
    }

    /// 单对象直传 URL：只授权该 key 的 PUT，TTL 由配置决定
    pub fn presign_put(&self, sha: &str) -> String {
        self.presign("PUT", &object_key(sha), &[])
    }

    /// 下载直链；`disposition` 用于让浏览器按原文件名下载/内联预览
    pub fn presign_get(&self, sha: &str, disposition: Option<&str>) -> String {
        match disposition {
            Some(d) => self.presign(
                "GET",
                &object_key(sha),
                &[("response-content-disposition", d.to_string())],
            ),
            None => self.presign("GET", &object_key(sha), &[]),
        }
    }

    /// 对象是否存在；存在返回字节数（秒传判定与大小校验共用）
    pub async fn head(&self, sha: &str) -> Option<u64> {
        let url = self.presign("HEAD", &object_key(sha), &[]);
        let resp = self.http.head(&url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        resp.headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
    }

    /// 服务端中转上传（阶段一：分片合并后落对象存储；阶段二改为 Multipart 直传）
    pub async fn put_file(&self, sha: &str, path: &Path, size: u64) -> Result<(), ErrorCode> {
        let url = self.presign("PUT", &object_key(sha), &[]);
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|_| ErrorCode::Internal)?;
        let stream = tokio_util::io::ReaderStream::new(file);
        let body = reqwest::Body::wrap_stream(stream);
        let resp = self
            .http
            .put(&url)
            .header(reqwest::header::CONTENT_LENGTH, size)
            .body(body)
            .send()
            .await
            .map_err(|_| ErrorCode::Internal)?;
        if !resp.status().is_success() {
            tracing::warn!(status = %resp.status(), "对象存储上传失败");
            return Err(ErrorCode::Internal);
        }
        Ok(())
    }

    /// 生成含查询串签名的 URL
    fn presign(&self, method: &str, key: &str, extra: &[(&str, String)]) -> String {
        let now = Utc::now();
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date = now.format("%Y%m%d").to_string();
        let scope = format!("{date}/{}/s3/aws4_request", self.region);
        let credential = format!("{}/{}", self.access_key, scope);

        let mut params: Vec<(String, String)> = vec![
            ("X-Amz-Algorithm".into(), "AWS4-HMAC-SHA256".into()),
            ("X-Amz-Credential".into(), credential),
            ("X-Amz-Date".into(), amz_date.clone()),
            (
                "X-Amz-Expires".into(),
                self.presign_ttl.as_secs().to_string(),
            ),
            ("X-Amz-SignedHeaders".into(), "host".into()),
        ];
        for (k, v) in extra {
            params.push(((*k).to_string(), v.clone()));
        }
        params.sort_by(|a, b| a.0.cmp(&b.0));

        let canonical_query = params
            .iter()
            .map(|(k, v)| format!("{}={}", uri_encode(k), uri_encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        let canonical_uri = format!("/{}/{}", self.bucket, uri_encode_path(key));
        let canonical_request = format!(
            "{method}\n{canonical_uri}\n{canonical_query}\nhost:{}\n\nhost\nUNSIGNED-PAYLOAD",
            self.host
        );
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
            hex::encode(Sha256::digest(canonical_request.as_bytes()))
        );

        let k_date = hmac(
            format!("AWS4{}", self.secret_key).as_bytes(),
            date.as_bytes(),
        );
        let k_region = hmac(&k_date, self.region.as_bytes());
        let k_service = hmac(&k_region, b"s3");
        let k_signing = hmac(&k_service, b"aws4_request");
        let signature = hex::encode(hmac(&k_signing, string_to_sign.as_bytes()));

        format!(
            "{}/{}/{}?{}&X-Amz-Signature={}",
            self.endpoint,
            self.bucket,
            uri_encode_path(key),
            canonical_query,
            signature
        )
    }
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC 支持任意长度密钥");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// RFC 3986 非保留字符以外一律百分号编码（大写十六进制）
fn uri_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 路径编码：保留分隔符 `/`
fn uri_encode_path(input: &str) -> String {
    input
        .split('/')
        .map(uri_encode)
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> common::config::S3Config {
        common::config::S3Config {
            endpoint: "http://127.0.0.1:9000/".into(),
            region: "us-east-1".into(),
            bucket: "eim-files".into(),
            access_key: "ak".into(),
            secret_key: "sk".into(),
            force_path_style: true,
            presign_ttl_secs: 900,
        }
    }

    #[test]
    fn presign_contains_required_params() {
        let s3 = S3Store::new(&cfg()).unwrap();
        let sha = "a".repeat(64);
        let url = s3.presign_put(&sha);
        assert!(url.starts_with("http://127.0.0.1:9000/eim-files/blobs/aa/"));
        assert!(url.contains("X-Amz-Algorithm=AWS4-HMAC-SHA256"));
        assert!(url.contains("X-Amz-SignedHeaders=host"));
        assert!(url.contains("X-Amz-Expires=900"));
        assert!(url.contains("X-Amz-Signature="));
    }

    #[test]
    fn presign_get_carries_disposition() {
        let s3 = S3Store::new(&cfg()).unwrap();
        let sha = "b".repeat(64);
        let url = s3.presign_get(&sha, Some("attachment; filename=\"a.txt\""));
        assert!(url.contains("response-content-disposition="));
        assert!(url.contains("X-Amz-Signature="));
    }

    #[test]
    fn rejects_incomplete_config() {
        let mut c = cfg();
        c.secret_key.clear();
        assert!(S3Store::new(&c).is_err());
    }

    #[test]
    fn encodes_non_ascii_and_special_chars() {
        assert_eq!(uri_encode("a b+c"), "a%20b%2Bc");
        assert_eq!(uri_encode_path("a/b c"), "a/b%20c");
    }
}
