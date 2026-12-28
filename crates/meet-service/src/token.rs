//! LiveKit 令牌签发与 Webhook 验签
//!
//! 令牌格式与 LiveKit 官方 SDK 一致：HS256 JWT，`iss` = API Key，
//! `sub` = 参会人 identity，`video` = VideoGrants。
//! 前端只拿到短 TTL 令牌，不接触 API Secret。
//!
//! Webhook 由 LiveKit 用 API Secret 签名，JWT 的 `sha256` claim 是原始
//! 请求体的 SHA-256（Base64 URL-safe 无填充），两者都必须校验。

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use common::config::LiveKitConfig;
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// 允许发布的媒体源（普通参会人）
const DEFAULT_SOURCES: &[&str] = &["camera", "microphone", "screen_share", "screen_share_audio"];

/// 令牌层限制屏幕共享时，仅保留摄像头与麦克风
const NO_SCREEN_SOURCES: &[&str] = &["camera", "microphone"];

/// LiveKit 视频授权
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
pub struct VideoGrants {
    /// LiveKit v1.13 的 RoomService 管理接口（如 DeleteRoom）需要 roomCreate 授权
    pub room_create: bool,
    pub room_join: bool,
    pub room: Option<String>,
    pub can_publish: bool,
    pub can_subscribe: bool,
    pub can_publish_data: bool,
    pub can_publish_sources: Vec<String>,
    pub can_update_own_metadata: bool,
    pub room_admin: bool,
}

/// 入会令牌 claims（LiveKit AccessToken）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessTokenClaims {
    pub exp: i64,
    pub iss: String,
    pub nbf: i64,
    /// 参会人 identity（= 用户 id）
    pub sub: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<String>,
    pub video: VideoGrants,
}

/// Webhook JWT claims
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookClaims {
    pub exp: i64,
    #[serde(default)]
    pub iss: Option<String>,
    /// 原始请求体 SHA-256（Base64 URL-safe 无填充）
    #[serde(default)]
    pub sha256: String,
}

fn encoding_key(cfg: &LiveKitConfig) -> EncodingKey {
    EncodingKey::from_secret(cfg.api_secret.as_bytes())
}

fn decoding_key(cfg: &LiveKitConfig) -> DecodingKey {
    DecodingKey::from_secret(cfg.api_secret.as_bytes())
}

/// 签发入会令牌，返回（token, 过期时间 unix 秒）
pub fn sign_access_token(
    cfg: &LiveKitConfig,
    room: &str,
    identity: &str,
    name: &str,
    metadata: Option<String>,
    allow_screen_share: bool,
    now: i64,
) -> anyhow::Result<(String, i64)> {
    anyhow::ensure!(cfg.is_configured(), "LiveKit API Key/Secret 未配置");
    anyhow::ensure!(!room.is_empty(), "房间名不能为空");
    anyhow::ensure!(!identity.is_empty(), "用户 identity 不能为空");

    let ttl = cfg.token_ttl_secs.max(60);
    let exp = now + ttl;
    let sources = if allow_screen_share {
        DEFAULT_SOURCES
    } else {
        NO_SCREEN_SOURCES
    };
    let claims = AccessTokenClaims {
        exp,
        iss: cfg.api_key.clone(),
        nbf: now,
        sub: identity.to_string(),
        name: (!name.is_empty()).then(|| name.to_string()),
        metadata,
        video: VideoGrants {
            room_create: false,
            room_join: true,
            room: Some(room.to_string()),
            can_publish: true,
            can_subscribe: true,
            can_publish_data: true,
            can_publish_sources: sources.iter().map(|s| s.to_string()).collect(),
            can_update_own_metadata: true,
            room_admin: false,
        },
    };
    let token = encode(&Header::new(Algorithm::HS256), &claims, &encoding_key(cfg))?;
    Ok((token, exp))
}

/// 服务端管理令牌（DeleteRoom 等 Twirp 接口）
pub fn sign_room_admin_token(cfg: &LiveKitConfig, room: &str, now: i64) -> anyhow::Result<String> {
    anyhow::ensure!(cfg.is_configured(), "LiveKit API Key/Secret 未配置");
    let claims = AccessTokenClaims {
        exp: now + 60,
        iss: cfg.api_key.clone(),
        nbf: now,
        sub: cfg.api_key.clone(),
        name: None,
        metadata: None,
        video: VideoGrants {
            room_create: true,
            room: Some(room.to_string()),
            room_admin: true,
            ..Default::default()
        },
    };
    Ok(encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &encoding_key(cfg),
    )?)
}

/// 校验 LiveKit Webhook 的 Authorization JWT 与 body 哈希
pub fn verify_webhook(
    cfg: &LiveKitConfig,
    authorization: Option<&str>,
    body: &[u8],
) -> anyhow::Result<WebhookClaims> {
    anyhow::ensure!(cfg.is_configured(), "LiveKit API Key/Secret 未配置");
    let token = authorization
        .ok_or_else(|| anyhow::anyhow!("缺少 Authorization 头"))?
        .strip_prefix("Bearer ")
        .ok_or_else(|| anyhow::anyhow!("Authorization 格式错误"))?
        .trim();
    anyhow::ensure!(!token.is_empty(), "Webhook 令牌为空");

    let mut validation = Validation::new(Algorithm::HS256);
    validation.leeway = 5;
    let data = decode::<WebhookClaims>(token, &decoding_key(cfg), &validation)?;
    let claims = data.claims;
    if let Some(iss) = &claims.iss {
        anyhow::ensure!(iss == &cfg.api_key, "Webhook 签发方不匹配");
    }

    let digest = URL_SAFE_NO_PAD.encode(Sha256::digest(body));
    anyhow::ensure!(
        digest == claims.sha256,
        "Webhook body 哈希校验失败（可能被篡改）"
    );
    Ok(claims)
}

/// 取消会议后删除房间，已不存在视为完成，其他错误交给后台重试
pub async fn delete_room(cfg: &LiveKitConfig, room: &str) -> anyhow::Result<()> {
    let now = chrono::Utc::now().timestamp();
    let token = sign_room_admin_token(cfg, room, now)?;
    let url = format!(
        "{}/twirp/livekit.RoomService/DeleteRoom",
        cfg.http_url().trim_end_matches('/')
    );
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()?;
    let resp = client
        .post(url)
        .bearer_auth(token)
        .json(&serde_json::json!({ "room": room }))
        .send()
        .await?;
    anyhow::ensure!(
        resp.status().is_success() || resp.status() == reqwest::StatusCode::NOT_FOUND,
        "LiveKit DeleteRoom 返回 {}",
        resp.status()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> LiveKitConfig {
        LiveKitConfig {
            url: "ws://127.0.0.1:7880".into(),
            api_key: "devkey".into(),
            api_secret: "devsecret".into(),
            token_ttl_secs: 3600,
            allow_screen_share: true,
        }
    }

    fn decode_token(token: &str) -> AccessTokenClaims {
        let mut validation = Validation::new(Algorithm::HS256);
        validation.validate_exp = false;
        decode::<AccessTokenClaims>(token, &DecodingKey::from_secret(b"devsecret"), &validation)
            .unwrap()
            .claims
    }

    #[test]
    fn room_admin_token_grants_room_create() {
        let token = sign_room_admin_token(&cfg(), "mtg_x", 1_700_000_000).unwrap();
        let claims = decode_token(&token);
        assert!(claims.video.room_admin);
        assert!(claims.video.room_create, "DeleteRoom 需要 roomCreate 授权");
        assert_eq!(claims.video.room.as_deref(), Some("mtg_x"));
    }

    #[test]
    fn access_token_grants_roundtrip() {
        let now = 1_700_000_000;
        let (token, exp) = sign_access_token(
            &cfg(),
            "mtg_abc",
            "user-1",
            "张明",
            Some(r#"{"dept":"产品部"}"#.into()),
            true,
            now,
        )
        .unwrap();
        assert_eq!(exp, now + 3600);

        let claims = decode_token(&token);
        assert_eq!(claims.iss, "devkey");
        assert_eq!(claims.sub, "user-1");
        assert_eq!(claims.name.as_deref(), Some("张明"));
        assert_eq!(claims.metadata.as_deref(), Some(r#"{"dept":"产品部"}"#));
        assert!(claims.video.room_join);
        assert_eq!(claims.video.room.as_deref(), Some("mtg_abc"));
        assert!(claims.video.can_publish);
        assert!(claims.video.can_subscribe);
        assert!(claims.video.can_publish_data);
        assert!(claims.video.can_update_own_metadata);
        assert!(!claims.video.room_admin);
        assert!(claims
            .video
            .can_publish_sources
            .contains(&"screen_share".to_string()));
        assert!(claims
            .video
            .can_publish_sources
            .contains(&"screen_share_audio".to_string()));
    }

    #[test]
    fn host_mode_omits_screen_share_sources() {
        let (token, _) = sign_access_token(
            &cfg(),
            "mtg_abc",
            "user-1",
            "张明",
            None,
            false,
            1_700_000_000,
        )
        .unwrap();
        let claims = decode_token(&token);
        assert!(!claims
            .video
            .can_publish_sources
            .iter()
            .any(|s| s.starts_with("screen_share")));
        assert!(claims
            .video
            .can_publish_sources
            .contains(&"camera".to_string()));
        assert!(claims
            .video
            .can_publish_sources
            .contains(&"microphone".to_string()));
    }

    #[test]
    fn access_token_rejects_invalid_input() {
        let mut empty_secret = cfg();
        empty_secret.api_secret = String::new();
        assert!(sign_access_token(&empty_secret, "r", "u", "n", None, true, 0).is_err());
        assert!(sign_access_token(&cfg(), "", "u", "n", None, true, 0).is_err());
        assert!(sign_access_token(&cfg(), "r", "", "n", None, true, 0).is_err());
    }

    fn webhook_token(secret: &str, body: &[u8], exp: i64, iss: &str) -> String {
        let claims = serde_json::json!({
            "exp": exp,
            "iss": iss,
            "sha256": URL_SAFE_NO_PAD.encode(Sha256::digest(body)),
        });
        encode(
            &Header::new(Algorithm::HS256),
            &claims,
            &EncodingKey::from_secret(secret.as_bytes()),
        )
        .unwrap()
    }

    #[test]
    fn webhook_valid_signature_accepted() {
        let body = br#"{"event":"room_started","room":{"name":"mtg_abc"}}"#;
        let token = webhook_token(
            "devsecret",
            body,
            chrono::Utc::now().timestamp() + 60,
            "devkey",
        );
        let header = format!("Bearer {token}");
        let claims = verify_webhook(&cfg(), Some(&header), body).unwrap();
        assert_eq!(claims.iss.as_deref(), Some("devkey"));
    }

    #[test]
    fn webhook_tampered_body_rejected() {
        let body = br#"{"event":"room_started","room":{"name":"mtg_abc"}}"#;
        let token = webhook_token(
            "devsecret",
            body,
            chrono::Utc::now().timestamp() + 60,
            "devkey",
        );
        let header = format!("Bearer {token}");
        let tampered = br#"{"event":"room_finished","room":{"name":"mtg_abc"}}"#;
        assert!(verify_webhook(&cfg(), Some(&header), tampered).is_err());
    }

    #[test]
    fn webhook_wrong_secret_or_issuer_rejected() {
        let body = b"{}";
        let exp = chrono::Utc::now().timestamp() + 60;
        let wrong_secret = webhook_token("other", body, exp, "devkey");
        assert!(verify_webhook(&cfg(), Some(&format!("Bearer {wrong_secret}")), body).is_err());
        let wrong_iss = webhook_token("devsecret", body, exp, "other-key");
        assert!(verify_webhook(&cfg(), Some(&format!("Bearer {wrong_iss}")), body).is_err());
    }

    #[test]
    fn webhook_missing_or_malformed_header_rejected() {
        let body = b"{}";
        assert!(verify_webhook(&cfg(), None, body).is_err());
        assert!(verify_webhook(&cfg(), Some("Token abc"), body).is_err());
        assert!(verify_webhook(&cfg(), Some("Bearer "), body).is_err());
        assert!(verify_webhook(&cfg(), Some("Bearer not-a-jwt"), body).is_err());
    }

    #[test]
    fn http_url_conversion() {
        assert_eq!(cfg().http_url(), "http://127.0.0.1:7880");
        let mut secure = cfg();
        secure.url = "wss://livekit.example.com".into();
        assert_eq!(secure.http_url(), "https://livekit.example.com");
    }

    #[test]
    fn room_admin_token_has_admin_grant() {
        let now = 1_700_000_000;
        let token = sign_room_admin_token(&cfg(), "mtg_abc", now).unwrap();
        let claims = decode_token(&token);
        assert!(claims.video.room_admin);
        assert_eq!(claims.video.room.as_deref(), Some("mtg_abc"));
        assert_eq!(claims.exp, now + 60);
        // 管理令牌不授予入会/发布能力
        assert!(!claims.video.room_join);
        assert!(!claims.video.can_publish);
    }

    #[test]
    fn webhook_unconfigured_rejected() {
        let mut c = cfg();
        c.api_secret.clear();
        assert!(verify_webhook(&c, Some("Bearer x"), b"{}").is_err());
    }

    #[tokio::test]
    async fn delete_room_calls_twirp_endpoint() {
        use axum::extract::Json as AxumJson;
        use axum::http::{HeaderMap, StatusCode};
        use axum::routing::post;
        use serde_json::Value;

        async fn handler(headers: HeaderMap, AxumJson(body): AxumJson<Value>) -> StatusCode {
            let ok = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with("Bearer "));
            assert!(ok, "缺少 Bearer 令牌");
            assert_eq!(body["room"], "mtg_x");
            StatusCode::OK
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = axum::Router::new().route("/twirp/livekit.RoomService/DeleteRoom", post(handler));
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let mut c = cfg();
        c.url = format!("ws://127.0.0.1:{port}");
        delete_room(&c, "mtg_x").await.unwrap();
    }

    #[tokio::test]
    async fn delete_room_requires_livekit_config() {
        let mut c = cfg();
        c.api_key.clear();
        assert!(delete_room(&c, "mtg_x").await.is_err());
    }
}
