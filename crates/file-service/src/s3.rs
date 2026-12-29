//! S3 兼容对象存储（MinIO）客户端：预签名直传 / 直下 + 服务端校验
//!
//! 只实现文件服务需要的动作，不引入 AWS SDK（避免巨大的传递依赖）：
//! - `presign_put`：单对象直传 URL（客户端直连对象存储，文件流不过业务服务）
//! - `presign_get`：下载直链（支持 Range，由对象存储原生实现）
//! - `head`：秒传判定与大小校验
//! - `put_file`：服务端中转上传（未开启直传时的兜底落存储）
//! - Multipart：`create_multipart` / `presign_upload_part` / `list_parts` /
//!   `complete_multipart` / `abort_multipart`，大文件分片直传与断点续传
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

pub(crate) fn staging_key(id: uuid::Uuid) -> String {
    format!("staging/uploads/{id}")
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

    /// Client write permission is scoped to this upload's staging object.
    pub fn presign_staged_put(&self, upload_id: uuid::Uuid) -> String {
        self.presign("PUT", &staging_key(upload_id), &[])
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
        self.head_key(&object_key(sha)).await
    }

    pub(crate) async fn head_key(&self, key: &str) -> Option<u64> {
        let url = self.presign("HEAD", key, &[]);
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
            .timeout(Duration::from_secs(180))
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

    /// Read one bounded snapshot of an object. Only these verified bytes may be published.
    pub(crate) async fn download_snapshot(
        &self,
        key: &str,
        target: &Path,
        expected_size: u64,
    ) -> Result<(String, Vec<u8>), ErrorCode> {
        use tokio::io::AsyncWriteExt;

        let mut response = self
            .http
            .get(self.presign("GET", key, &[]))
            .timeout(Duration::from_secs(180))
            .send()
            .await
            .map_err(|_| ErrorCode::ServiceUnavailable)?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(ErrorCode::NotFound);
        }
        if !response.status().is_success() {
            return Err(ErrorCode::ServiceUnavailable);
        }
        if response
            .content_length()
            .is_some_and(|length| length != expected_size)
        {
            return Err(ErrorCode::BadRequest);
        }
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)
            .await
            .map_err(|_| ErrorCode::Internal)?;
        let mut hash = Sha256::new();
        let mut head = Vec::with_capacity(16);
        let mut size = 0_u64;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| ErrorCode::ServiceUnavailable)?
        {
            size = size
                .checked_add(chunk.len() as u64)
                .ok_or(ErrorCode::FileTooLarge)?;
            if size > expected_size {
                return Err(ErrorCode::BadRequest);
            }
            head.extend_from_slice(&chunk[..chunk.len().min(16 - head.len())]);
            hash.update(&chunk);
            file.write_all(&chunk)
                .await
                .map_err(|_| ErrorCode::Internal)?;
        }
        if size != expected_size {
            return Err(ErrorCode::BadRequest);
        }
        file.flush().await.map_err(|_| ErrorCode::Internal)?;
        Ok((hex::encode(hash.finalize()), head))
    }

    pub(crate) async fn remove_staged(&self, upload_id: uuid::Uuid) -> Result<(), ErrorCode> {
        let response = self
            .http
            .delete(self.presign("DELETE", &staging_key(upload_id), &[]))
            .send()
            .await
            .map_err(|_| ErrorCode::ServiceUnavailable)?;
        if response.status().is_success() || response.status() == reqwest::StatusCode::NOT_FOUND {
            Ok(())
        } else {
            Err(ErrorCode::ServiceUnavailable)
        }
    }

    /// 删除已落盘的对象（最后一个引用该 blob 的元数据被删除时调用）
    pub(crate) async fn remove_object(&self, sha: &str) -> Result<(), ErrorCode> {
        let response = self
            .http
            .delete(self.presign("DELETE", &object_key(sha), &[]))
            .send()
            .await
            .map_err(|_| ErrorCode::ServiceUnavailable)?;
        if response.status().is_success() || response.status() == reqwest::StatusCode::NOT_FOUND {
            Ok(())
        } else {
            Err(ErrorCode::ServiceUnavailable)
        }
    }

    // ==================== Multipart（大文件分片直传） ====================

    /// 发起分片上传，返回对象存储分配的 uploadId
    pub async fn create_multipart(&self, key: &str) -> Result<String, ErrorCode> {
        let url = self.presign("POST", key, &[("uploads", String::new())]);
        let resp = self
            .http
            .post(&url)
            .header(reqwest::header::CONTENT_LENGTH, "0")
            .send()
            .await
            .map_err(|_| ErrorCode::Internal)?;
        if !resp.status().is_success() {
            tracing::warn!(status = %resp.status(), "发起分片上传失败");
            return Err(ErrorCode::Internal);
        }
        let body = resp.text().await.map_err(|_| ErrorCode::Internal)?;
        xml_tag(&body, "UploadId")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or(ErrorCode::Internal)
    }

    /// 单个分片的预签名直传 URL（`number` 从 1 开始，与 S3 一致）
    pub fn presign_upload_part(&self, key: &str, upload_id: &str, number: u32) -> String {
        self.presign(
            "PUT",
            key,
            &[
                ("partNumber", number.to_string()),
                ("uploadId", upload_id.to_string()),
            ],
        )
    }

    /// 已上传分片（续传与合并的依据）；超过 1000 片时自动翻页取全量
    pub async fn list_parts(&self, key: &str, upload_id: &str) -> Result<Vec<PartInfo>, ErrorCode> {
        let mut parts: Vec<PartInfo> = Vec::new();
        let mut marker: Option<String> = None;
        loop {
            let mut extra = vec![("uploadId", upload_id.to_string())];
            if let Some(marker) = &marker {
                extra.push(("part-number-marker", marker.clone()));
            }
            let url = self.presign("GET", key, &extra);
            let resp = self
                .http
                .get(&url)
                .send()
                .await
                .map_err(|_| ErrorCode::Internal)?;
            if !resp.status().is_success() {
                return Err(ErrorCode::Internal);
            }
            let body = resp.text().await.map_err(|_| ErrorCode::Internal)?;
            parts.extend(parse_parts(&body));
            let truncated = xml_tag(&body, "IsTruncated")
                .map(|v| v.trim().eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            match xml_tag(&body, "NextPartNumberMarker")
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
            {
                Some(next) if truncated => marker = Some(next),
                _ => break,
            }
        }
        parts.sort_by_key(|p| p.number);
        Ok(parts)
    }

    /// 合并分片；`parts` 的 ETag 必须取自 `list_parts`（含引号的原值）
    pub async fn complete_multipart(
        &self,
        key: &str,
        upload_id: &str,
        parts: &[PartInfo],
    ) -> Result<(), ErrorCode> {
        let mut body = String::from("<CompleteMultipartUpload>");
        for part in parts {
            body.push_str(&format!(
                "<Part><PartNumber>{}</PartNumber><ETag>{}</ETag></Part>",
                part.number, part.etag
            ));
        }
        body.push_str("</CompleteMultipartUpload>");

        let url = self.presign("POST", key, &[("uploadId", upload_id.to_string())]);
        let resp = self
            .http
            .post(&url)
            .header(reqwest::header::CONTENT_TYPE, "application/xml")
            .body(body)
            .send()
            .await
            .map_err(|_| ErrorCode::Internal)?;
        let status = resp.status();
        // S3 合并失败仍可能返回 200 + <Error> 体，两者都要判
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() || text.contains("<Error>") {
            tracing::warn!(
                %status,
                "合并分片失败"
            );
            return Err(ErrorCode::Internal);
        }
        Ok(())
    }

    /// 放弃分片上传：取消会话与过期清理时回收存储侧的未合并数据
    pub async fn abort_multipart(&self, key: &str, upload_id: &str) -> Result<(), ErrorCode> {
        let url = self.presign("DELETE", key, &[("uploadId", upload_id.to_string())]);
        let resp = self
            .http
            .delete(&url)
            .send()
            .await
            .map_err(|_| ErrorCode::Internal)?;
        if !resp.status().is_success() && resp.status() != reqwest::StatusCode::NOT_FOUND {
            return Err(ErrorCode::Internal);
        }
        Ok(())
    }

    /// 下发桶 CORS 规则（S3 `PutBucketCors`）。
    ///
    /// 浏览器直传是跨域 PUT，需要对象存储放行站点 Origin 并暴露 ETag；
    /// MinIO 默认放行任意 Origin，收紧白名单或换 AWS S3 时才需要显式下发。
    /// `origins` 为空时不动桶策略。
    pub async fn put_bucket_cors(&self, origins: &[String]) -> Result<(), ErrorCode> {
        let origins: Vec<&str> = origins
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        if origins.is_empty() {
            return Ok(());
        }
        let mut allowed = String::new();
        for origin in origins.iter().take(100) {
            allowed.push_str(&format!(
                "<AllowedOrigin>{}</AllowedOrigin>",
                escape_xml(origin)
            ));
        }
        let body = format!(
            "<CORSConfiguration><CORSRule>{allowed}\
             <AllowedMethod>GET</AllowedMethod><AllowedMethod>PUT</AllowedMethod>\
             <AllowedMethod>HEAD</AllowedMethod><AllowedHeader>*</AllowedHeader>\
             <ExposeHeader>ETag</ExposeHeader><MaxAgeSeconds>3600</MaxAgeSeconds>\
             </CORSRule></CORSConfiguration>"
        );
        self.signed_put(&format!("/{}", self.bucket), "cors=", &body)
            .await
    }

    /// 桶级 PUT（SigV4 头签名，载荷参与签名）；用于 CORS 这类非对象请求
    async fn signed_put(&self, path: &str, query: &str, body: &str) -> Result<(), ErrorCode> {
        let now = Utc::now();
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date = now.format("%Y%m%d").to_string();
        let scope = format!("{date}/{}/s3/aws4_request", self.region);
        let payload_hash = hex::encode(Sha256::digest(body.as_bytes()));
        let canonical_headers = format!(
            "host:{}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n",
            self.host
        );
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";
        let canonical_request =
            format!("PUT\n{path}\n{query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}");
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
            hex::encode(Sha256::digest(canonical_request.as_bytes()))
        );
        let signature = hex::encode(hmac(&self.signing_key(&date), string_to_sign.as_bytes()));
        let authorization = format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
            self.access_key
        );
        let resp = self
            .http
            .put(format!("{}{path}?{query}", self.endpoint))
            .header("x-amz-date", &amz_date)
            .header("x-amz-content-sha256", &payload_hash)
            .header(reqwest::header::AUTHORIZATION, authorization)
            .header(reqwest::header::CONTENT_TYPE, "application/xml")
            .body(body.to_string())
            .send()
            .await
            .map_err(|_| ErrorCode::Internal)?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            if status == reqwest::StatusCode::NOT_IMPLEMENTED {
                // MinIO 不实现桶级 CORS：跨域由其全局策略统一放行
                tracing::warn!(
                    "对象存储不支持桶级 CORS（PutBucketCors 501），跨域请用部署侧配置（MinIO: MINIO_API_CORS_ALLOW_ORIGIN）"
                );
            } else {
                tracing::warn!(
                    %status,
                    body = %text.chars().take(300).collect::<String>(),
                    "桶 CORS 下发失败"
                );
            }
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

        let signature = hex::encode(hmac(&self.signing_key(&date), string_to_sign.as_bytes()));

        format!(
            "{}/{}/{}?{}&X-Amz-Signature={}",
            self.endpoint,
            self.bucket,
            uri_encode_path(key),
            canonical_query,
            signature
        )
    }

    /// 派生签名密钥：AWS4 + 日期 / 区域 / 服务 / 终止串四层 HMAC
    fn signing_key(&self, date: &str) -> Vec<u8> {
        let k_date = hmac(
            format!("AWS4{}", self.secret_key).as_bytes(),
            date.as_bytes(),
        );
        let k_region = hmac(&k_date, self.region.as_bytes());
        let k_service = hmac(&k_region, b"s3");
        hmac(&k_service, b"aws4_request")
    }
}

/// 已上传分片（S3 ListParts 结果）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartInfo {
    /// 分片序号，从 1 开始
    pub number: u32,
    /// 对象存储返回的 ETag（含引号，合并时必须原样回传）
    pub etag: String,
    pub size: u64,
}

/// 取第一个 XML 标签的文本内容（极简解析：S3 响应结构固定且扁平）
fn xml_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(&xml[start..end])
}

/// 解析 ListParts 响应中的 `<Part>` 列表
fn parse_parts(xml: &str) -> Vec<PartInfo> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<Part>") {
        let after = &rest[start + "<Part>".len()..];
        let Some(end) = after.find("</Part>") else {
            break;
        };
        let block = &after[..end];
        if let (Some(number), Some(etag), Some(size)) = (
            xml_tag(block, "PartNumber"),
            xml_tag(block, "ETag"),
            xml_tag(block, "Size"),
        ) {
            if let (Ok(number), Ok(size)) = (number.trim().parse::<u32>(), size.trim().parse()) {
                out.push(PartInfo {
                    number,
                    etag: etag.trim().to_string(),
                    size,
                });
            }
        }
        rest = &after[end + "</Part>".len()..];
    }
    out
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC 支持任意长度密钥");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// XML 文本转义（来源只允许通配域名，仍需防止配置里的特殊字符破坏文档）
fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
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
            cors_origins: Vec::new(),
        }
    }

    #[test]
    fn presign_contains_required_params() {
        let s3 = S3Store::new(&cfg()).unwrap();
        let id = uuid::Uuid::new_v4();
        let url = s3.presign_staged_put(id);
        assert!(url.starts_with(&format!(
            "http://127.0.0.1:9000/eim-files/staging/uploads/{id}?"
        )));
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

    #[test]
    fn presign_upload_part_carries_part_number() {
        let s3 = S3Store::new(&cfg()).unwrap();
        let sha = "c".repeat(64);
        let url = s3.presign_upload_part(&sha, "up-1", 7);
        assert!(url.contains("partNumber=7"));
        assert!(url.contains("uploadId=up-1"));
        assert!(url.contains("X-Amz-Signature="));
    }

    #[test]
    fn parses_list_parts_and_upload_id() {
        let create = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
            <InitiateMultipartUploadResult><Bucket>eim-files</Bucket>\
            <UploadId>abc-123</UploadId></InitiateMultipartUploadResult>";
        assert_eq!(xml_tag(create, "UploadId"), Some("abc-123"));

        let listed = "<ListPartsResult><IsTruncated>false</IsTruncated>\
            <Part><PartNumber>2</PartNumber><ETag>\"e2\"</ETag><Size>10</Size></Part>\
            <Part><PartNumber>1</PartNumber><ETag>\"e1\"</ETag><Size>5242880</Size></Part>\
            </ListPartsResult>";
        let parts = parse_parts(listed);
        assert_eq!(
            parts,
            vec![
                PartInfo {
                    number: 2,
                    etag: "\"e2\"".into(),
                    size: 10
                },
                PartInfo {
                    number: 1,
                    etag: "\"e1\"".into(),
                    size: 5_242_880
                },
            ]
        );
    }
}
