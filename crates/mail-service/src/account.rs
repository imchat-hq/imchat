//! 用户邮箱账号（每人绑定自己的上游邮箱）
//!
//! - 表 `mail_accounts`：按 `user_id` 主键，保存 IMAP/SMTP 地址、端口、登录账号与
//!   加密后的密码/授权码；**不保存任何邮件正文/附件**。
//! - 密码使用 AES-256-GCM 加密（见 `crypto`），接口只返回 `password_set`。
//! - 表结构启动时幂等创建，参考 im-service 的 postgres.rs 初始化方式。

use crate::crypto::MailCipher;
use crate::store::{MailError, MailResult};
use serde::{Deserialize, Serialize};
use sqlx::postgres::PgPool;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS mail_accounts (
    user_id      UUID PRIMARY KEY,
    email        TEXT NOT NULL,
    imap_host    TEXT NOT NULL,
    imap_port    INT  NOT NULL DEFAULT 993,
    smtp_host    TEXT NOT NULL,
    smtp_port    INT  NOT NULL DEFAULT 465,
    username     TEXT NOT NULL,
    password_enc TEXT NOT NULL,
    created_at   BIGINT NOT NULL,
    updated_at   BIGINT NOT NULL
);

-- 客户端本机邮件缓存的加密根密钥（每用户随机 32 字节）。
-- 只下发给已登录的本人的请求；客户端用它派生 AES 密钥加密本机缓存，
-- 密钥不落客户端磁盘，其他人拿到缓存文件也无法解密。
CREATE TABLE IF NOT EXISTS mail_cache_keys (
    user_id    UUID PRIMARY KEY,
    secret     BYTEA NOT NULL,
    created_at BIGINT NOT NULL
);
"#;

const DEFAULT_IMAP_PORT: u16 = 993;
const DEFAULT_SMTP_PORT: u16 = 465;

/// 账号配置视图（绝不含密码明文/密文）
#[derive(Debug, Clone, Serialize)]
pub struct MailAccountView {
    pub configured: bool,
    pub email: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub username: String,
    pub password_set: bool,
}

impl MailAccountView {
    fn unconfigured() -> Self {
        Self {
            configured: false,
            email: String::new(),
            imap_host: String::new(),
            imap_port: DEFAULT_IMAP_PORT,
            smtp_host: String::new(),
            smtp_port: DEFAULT_SMTP_PORT,
            username: String::new(),
            password_set: false,
        }
    }
}

/// 保存/测试账号请求（password 为空 = 沿用已存密码）
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AccountInput {
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub imap_host: String,
    #[serde(default)]
    pub imap_port: Option<u16>,
    #[serde(default)]
    pub smtp_host: String,
    #[serde(default)]
    pub smtp_port: Option<u16>,
    #[serde(default)]
    pub username: String,
}

/// 解密后的连接凭据（仅进程内使用，不实现 Debug/Serialize 以免泄漏）
#[derive(Clone)]
pub struct MailCredentials {
    pub email: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub username: String,
    pub password: String,
}

/// 连接测试结果（分类错误便于前端给出针对性提示）
#[derive(Debug, Serialize)]
pub struct MailTestResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// auth / dns / port / tls / timeout / other
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

#[derive(Debug, sqlx::FromRow)]
struct AccountRow {
    email: String,
    imap_host: String,
    imap_port: i32,
    smtp_host: String,
    smtp_port: i32,
    username: String,
    password_enc: String,
}

pub struct MailAccountService {
    pool: PgPool,
    cipher: Arc<MailCipher>,
}

impl MailAccountService {
    /// 连接 PostgreSQL 并初始化表结构。
    pub async fn connect(
        url: &str,
        max_connections: u32,
        cipher: Arc<MailCipher>,
    ) -> anyhow::Result<Self> {
        let pool = common::pg::pg_pool(url, max_connections).await?;
        common::pg::apply_schema(&pool, "mail-service/accounts", SCHEMA).await?;
        tracing::info!("mail_accounts 表结构已就绪");
        Ok(Self { pool, cipher })
    }

    async fn row(&self, user: Uuid) -> MailResult<Option<AccountRow>> {
        sqlx::query_as::<_, AccountRow>(
            "SELECT email, imap_host, imap_port, smtp_host, smtp_port, username, password_enc \
             FROM mail_accounts WHERE user_id = $1",
        )
        .bind(user)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)
    }

    fn view_of(row: Option<&AccountRow>) -> MailAccountView {
        match row {
            None => MailAccountView::unconfigured(),
            Some(r) => MailAccountView {
                configured: true,
                email: r.email.clone(),
                imap_host: r.imap_host.clone(),
                imap_port: u16::try_from(r.imap_port).unwrap_or(DEFAULT_IMAP_PORT),
                smtp_host: r.smtp_host.clone(),
                smtp_port: u16::try_from(r.smtp_port).unwrap_or(DEFAULT_SMTP_PORT),
                username: r.username.clone(),
                password_set: !r.password_enc.is_empty(),
            },
        }
    }

    /// 当前用户账号配置（无密码）。
    pub async fn view(&self, user: Uuid) -> MailResult<MailAccountView> {
        let row = self.row(user).await?;
        Ok(Self::view_of(row.as_ref()))
    }

    /// 加载并解密连接凭据；未绑定 → `NotConfigured`。
    pub async fn credentials(&self, user: Uuid) -> MailResult<MailCredentials> {
        let row = self.row(user).await?.ok_or(MailError::NotConfigured)?;
        let password = self
            .cipher
            .decrypt(&row.password_enc)
            .map_err(|e| MailError::Backend(format!("邮箱凭据解密失败: {e}")))?;
        Ok(MailCredentials {
            email: row.email,
            imap_host: row.imap_host,
            imap_port: u16::try_from(row.imap_port).unwrap_or(DEFAULT_IMAP_PORT),
            smtp_host: row.smtp_host,
            smtp_port: u16::try_from(row.smtp_port).unwrap_or(DEFAULT_SMTP_PORT),
            username: row.username,
            password,
        })
    }

    /// 保存账号配置（password 为空时沿用旧密码）。
    pub async fn save(&self, user: Uuid, input: AccountInput) -> MailResult<MailAccountView> {
        let email = input.email.trim();
        if email.is_empty() || !email.contains('@') || !email.contains('.') {
            return Err(MailError::Invalid("邮箱地址无效".into()));
        }
        let imap_host = input.imap_host.trim();
        let smtp_host = input.smtp_host.trim();
        if imap_host.is_empty() {
            return Err(MailError::Invalid("请填写 IMAP 服务器地址".into()));
        }
        if smtp_host.is_empty() {
            return Err(MailError::Invalid("请填写 SMTP 服务器地址".into()));
        }
        let imap_port = input.imap_port.unwrap_or(DEFAULT_IMAP_PORT);
        let smtp_port = input.smtp_port.unwrap_or(DEFAULT_SMTP_PORT);
        if imap_port == 0 || smtp_port == 0 {
            return Err(MailError::Invalid("端口需在 1-65535 之间".into()));
        }
        let username = match input.username.trim() {
            "" => email.to_string(),
            v => v.to_string(),
        };

        let existing = self.row(user).await?;
        let password = input.password.trim();
        let password_enc = if password.is_empty() {
            existing
                .as_ref()
                .map(|r| r.password_enc.clone())
                .ok_or_else(|| MailError::Invalid("首次绑定请填写邮箱密码或授权码".into()))?
        } else {
            self.cipher
                .encrypt(password)
                .map_err(|e| MailError::Backend(format!("邮箱凭据加密失败: {e}")))?
        };

        let now = chrono::Utc::now().timestamp_millis();
        sqlx::query(
            "INSERT INTO mail_accounts \
             (user_id, email, imap_host, imap_port, smtp_host, smtp_port, username, \
              password_enc, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9) \
             ON CONFLICT (user_id) DO UPDATE SET \
               email = EXCLUDED.email, imap_host = EXCLUDED.imap_host, \
               imap_port = EXCLUDED.imap_port, smtp_host = EXCLUDED.smtp_host, \
               smtp_port = EXCLUDED.smtp_port, username = EXCLUDED.username, \
               password_enc = EXCLUDED.password_enc, updated_at = EXCLUDED.updated_at",
        )
        .bind(user)
        .bind(email)
        .bind(imap_host)
        .bind(i32::from(imap_port))
        .bind(smtp_host)
        .bind(i32::from(smtp_port))
        .bind(&username)
        .bind(&password_enc)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.view(user).await
    }

    /// 解绑（删除）当前用户邮箱账号。同时作废本机缓存密钥，
    /// 该账号此前缓存在各设备上的邮件随之无法解密。
    pub async fn delete(&self, user: Uuid) -> MailResult<()> {
        sqlx::query("DELETE FROM mail_accounts WHERE user_id = $1")
            .bind(user)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        sqlx::query("DELETE FROM mail_cache_keys WHERE user_id = $1")
            .bind(user)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    /// 本机缓存加密根密钥（32 字节随机数）；首次使用时创建。
    pub async fn cache_key(&self, user: Uuid) -> MailResult<Vec<u8>> {
        const SQL: &str = "SELECT secret FROM mail_cache_keys WHERE user_id = $1";
        if let Some(secret) = sqlx::query_scalar::<_, Vec<u8>>(SQL)
            .bind(user)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
        {
            return Ok(secret);
        }
        let mut secret = vec![0u8; 32];
        aes_gcm::aead::rand_core::RngCore::fill_bytes(&mut aes_gcm::aead::OsRng, &mut secret);
        // 同一用户两台设备同时首次请求时只保留先到的一条，后到的重新读取已存密钥
        let now = chrono::Utc::now().timestamp_millis();
        sqlx::query(
            "INSERT INTO mail_cache_keys (user_id, secret, created_at) VALUES ($1, $2, $3) \
             ON CONFLICT (user_id) DO NOTHING",
        )
        .bind(user)
        .bind(&secret)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        sqlx::query_scalar::<_, Vec<u8>>(SQL)
            .bind(user)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .ok_or_else(|| MailError::Backend("本机缓存密钥创建失败".into()))
    }

    /// 用请求配置（字段留空回退已存值、密码留空回退已存密码）实际测试连接。
    pub async fn test(&self, user: Uuid, input: AccountInput) -> MailResult<MailTestResult> {
        let existing = self.row(user).await?;
        let email = merge(&input.email, existing.as_ref().map(|r| r.email.as_str()));
        let imap_host = merge(
            &input.imap_host,
            existing.as_ref().map(|r| r.imap_host.as_str()),
        );
        let smtp_host = merge(
            &input.smtp_host,
            existing.as_ref().map(|r| r.smtp_host.as_str()),
        );
        let username = match input.username.trim() {
            "" => merge(&input.email, existing.as_ref().map(|r| r.username.as_str())),
            v => v.to_string(),
        };
        let imap_port = input.imap_port.unwrap_or_else(|| {
            existing
                .as_ref()
                .and_then(|r| u16::try_from(r.imap_port).ok())
                .unwrap_or(DEFAULT_IMAP_PORT)
        });
        let smtp_port = input.smtp_port.unwrap_or_else(|| {
            existing
                .as_ref()
                .and_then(|r| u16::try_from(r.smtp_port).ok())
                .unwrap_or(DEFAULT_SMTP_PORT)
        });
        if email.is_empty() || imap_host.is_empty() || smtp_host.is_empty() {
            return Err(MailError::Invalid(
                "请填写邮箱地址、IMAP 与 SMTP 服务器地址".into(),
            ));
        }
        if imap_port == 0 || smtp_port == 0 {
            return Err(MailError::Invalid("端口需在 1-65535 之间".into()));
        }
        let password = match input.password.trim() {
            "" => match &existing {
                Some(r) => self
                    .cipher
                    .decrypt(&r.password_enc)
                    .map_err(|e| MailError::Backend(format!("邮箱凭据解密失败: {e}")))?,
                None => return Err(MailError::Invalid("请填写邮箱密码或授权码".into())),
            },
            v => v.to_string(),
        };

        let creds = MailCredentials {
            email,
            imap_host,
            imap_port,
            smtp_host,
            smtp_port,
            username: if username.is_empty() {
                String::new()
            } else {
                username
            },
            password,
        };
        Ok(crate::imap_smtp::probe(&creds, Duration::from_secs(8)).await)
    }
}

fn merge(value: &str, fallback: Option<&str>) -> String {
    let v = value.trim();
    if v.is_empty() {
        fallback.unwrap_or("").to_string()
    } else {
        v.to_string()
    }
}

fn db_err(e: sqlx::Error) -> MailError {
    MailError::Backend(format!("邮箱账号库错误: {e}"))
}
