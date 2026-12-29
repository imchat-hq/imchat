//! Short-lived QR login transactions on the same Redis primary as session issuance.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use common::redis::RedisClient;
use ring::{digest, rand, signature};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;

const TTL: i64 = 120;
/// 手机确认后为电脑端输入动态口令预留的有效期
pub const APPROVAL_TTL: i64 = 120;
pub const QR_LOGIN_POLL_INTERVAL_MS: u64 = 2000;
pub const BROWSER_COOKIE: &str = "__Secure-eim_qr_browser";

#[derive(Debug, Clone, Copy)]
pub enum QrLoginError {
    Invalid,
    Unavailable,
    RateLimited(u64),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileApproval {
    pub user: Uuid,
    pub access: Uuid,
    pub password_changed_at: i64,
    pub challenge: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Stage {
    Pending,
    Scanned(MobileApproval),
    Approved(MobileApproval),
    Cancelled,
    Consumed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    poll: String,
    browser: String,
    pub expires_at: i64,
    pub client_ip: String,
    pub client_name: String,
    pub matching_code: String,
    pub stage: Stage,
}

pub struct QrLoginStore {
    redis: Option<Arc<RedisClient>>,
}

impl Default for QrLoginStore {
    fn default() -> Self {
        Self::new()
    }
}

impl QrLoginStore {
    pub fn new() -> Self {
        Self {
            redis: RedisClient::from_env(),
        }
    }

    fn redis(&self) -> Result<&RedisClient, QrLoginError> {
        self.redis.as_deref().ok_or(QrLoginError::Unavailable)
    }

    pub async fn limit(
        &self,
        scope: &str,
        subject: &str,
        window: u64,
        max: i64,
    ) -> Result<(), QrLoginError> {
        let bucket = now() as u64 / window;
        let key = format!("eim:qr:rate:{scope}:{bucket}:{}", hash(subject));
        let count = self
            .redis()?
            .increment_with_expiry(&key, window * 2)
            .await
            .map_err(|_| QrLoginError::Unavailable)?;
        if count > max {
            return Err(QrLoginError::RateLimited(window - now() as u64 % window));
        }
        Ok(())
    }

    pub async fn start(
        &self,
        ip: &str,
        agent: &str,
        browser: &str,
    ) -> Result<(String, String, Entry), QrLoginError> {
        self.limit("start-ip", ip, 60, 20).await?;
        self.limit("start-browser", browser, 60, 3).await?;
        // Bounds the total number of 120-second transactions across all replicas.
        self.limit("start-global", "all", 60, 2400).await?;
        let qr = secret()?;
        let poll = secret()?;
        let entry = Entry {
            poll: hash(&poll),
            browser: hash(browser),
            expires_at: now() + TTL,
            client_ip: ip.to_owned(),
            client_name: browser_name(agent).to_owned(),
            matching_code: qr.chars().take(6).collect(),
            stage: Stage::Pending,
        };
        self.set(&qr, None, &entry).await?;
        Ok((qr.clone(), format!("{qr}.{poll}"), entry))
    }

    pub async fn get(&self, qr: &str) -> Result<(String, Entry), QrLoginError> {
        if !valid_secret(qr) {
            return Err(QrLoginError::Invalid);
        }
        let raw = self
            .redis()?
            .get(&format!("eim:qr:{}", hash(qr)))
            .await
            .map_err(|_| QrLoginError::Unavailable)?
            .ok_or(QrLoginError::Invalid)?;
        let entry: Entry = serde_json::from_str(&raw).map_err(|_| QrLoginError::Unavailable)?;
        if entry.expires_at <= now() {
            return Err(QrLoginError::Invalid);
        }
        Ok((raw, entry))
    }

    pub async fn set(
        &self,
        qr: &str,
        previous: Option<&str>,
        entry: &Entry,
    ) -> Result<(), QrLoginError> {
        let remaining = entry.expires_at - now();
        if remaining <= 0 {
            return Err(QrLoginError::Invalid);
        }
        let value = serde_json::to_string(entry).map_err(|_| QrLoginError::Unavailable)?;
        let committed = self
            .redis()?
            .compare_set_ex(
                &format!("eim:qr:{}", hash(qr)),
                previous,
                &value,
                remaining as u64,
            )
            .await
            .map_err(|_| QrLoginError::Unavailable)?;
        if !committed {
            return Err(QrLoginError::Invalid);
        }
        Ok(())
    }

    pub async fn bind_device(&self, access: Uuid, key: &str) -> Result<(), QrLoginError> {
        let redis = self.redis()?;
        let slot = format!("eim:qr:device:{access}");
        let encoded = hash(key);
        if redis
            .compare_set_ex(&slot, None, &encoded, 86400)
            .await
            .map_err(|_| QrLoginError::Unavailable)?
            || redis
                .get(&slot)
                .await
                .map_err(|_| QrLoginError::Unavailable)?
                .as_deref()
                == Some(encoded.as_str())
        {
            Ok(())
        } else {
            Err(QrLoginError::Invalid)
        }
    }

    pub async fn poll(
        &self,
        token: &str,
        browser: &str,
    ) -> Result<(String, String, Entry), QrLoginError> {
        let (qr, poll) = token.split_once('.').ok_or(QrLoginError::Invalid)?;
        let (raw, entry) = self.get(qr).await?;
        if !valid_secret(poll) || entry.poll != hash(poll) || entry.browser != hash(browser) {
            return Err(QrLoginError::Invalid);
        }
        let poll_gate = format!("eim:qr:poll:{}", hash(qr));
        if !self
            .redis()?
            .compare_set_ex(&poll_gate, None, "1", 2)
            .await
            .map_err(|_| QrLoginError::Unavailable)?
        {
            return Err(QrLoginError::RateLimited(2));
        }
        Ok((qr.to_owned(), raw, entry))
    }
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

pub fn secret() -> Result<String, QrLoginError> {
    let bytes = rand::generate::<[u8; 32]>(&rand::SystemRandom::new())
        .map_err(|_| QrLoginError::Unavailable)?
        .expose();
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub fn valid_secret(value: &str) -> bool {
    value.len() == 43 && URL_SAFE_NO_PAD.decode(value).is_ok_and(|v| v.len() == 32)
}

fn hash(value: &str) -> String {
    URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, value.as_bytes()))
}

pub fn valid_public_key(value: &str) -> bool {
    value.len() == 87
        && URL_SAFE_NO_PAD
            .decode(value)
            .is_ok_and(|key| key.len() == 65 && key[0] == 4)
}

pub fn verify_proof(public_key: &str, qr: &str, challenge: &str, proof: &str) -> bool {
    if !valid_public_key(public_key) || proof.len() > 128 {
        return false;
    }
    let (Ok(key), Ok(proof)) = (
        URL_SAFE_NO_PAD.decode(public_key),
        URL_SAFE_NO_PAD.decode(proof),
    ) else {
        return false;
    };
    let message = format!("IM-Chat QR approval v1\n{qr}\n{challenge}");
    signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_ASN1, key)
        .verify(message.as_bytes(), &proof)
        .is_ok()
}

fn browser_name(agent: &str) -> &'static str {
    if agent.contains("Windows") {
        "Windows 浏览器"
    } else if agent.contains("Macintosh") {
        "macOS 浏览器"
    } else {
        "网页浏览器"
    }
}
