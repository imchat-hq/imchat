//! 文件夹角色与能力持久化
//!
//! 角色归属的优先级：`manual`（管理端指定）> `auto`（自动探测）。
//! 星标 / 回收站 / 归档 / 标签落服务器还是数据库，由这里的结论决定。
//!
//! 与 `account.rs` 共用同一 PostgreSQL：用户级业务数据不进配置中心，
//! 将来也不迁移（多租户、要审计、要与邮件数据同库）。

use crate::store::{FolderDiscovery, MailError, MailResult};
use serde::{Deserialize, Serialize};
use sqlx::postgres::{PgPool, PgPoolOptions};
use std::time::Duration;
use uuid::Uuid;

/// 参与角色映射的四个文件夹（收件箱固定叫 INBOX，不需要映射）
pub const ROLES: [&str; 4] = ["sent", "drafts", "trash", "archive"];

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS mail_folder_roles (
    user_id     UUID    NOT NULL,
    role        TEXT    NOT NULL,
    mailbox     TEXT    NOT NULL,
    source      TEXT    NOT NULL,
    stale       BOOLEAN NOT NULL DEFAULT FALSE,
    updated_by  UUID,
    updated_at  BIGINT  NOT NULL,
    PRIMARY KEY (user_id, role)
);

CREATE TABLE IF NOT EXISTS mail_capabilities (
    user_id       UUID PRIMARY KEY,
    can_move      BOOLEAN NOT NULL DEFAULT FALSE,
    can_uidplus   BOOLEAN NOT NULL DEFAULT FALSE,
    can_create    BOOLEAN NOT NULL DEFAULT FALSE,
    probed_at     BIGINT  NOT NULL,
    probe_version INT     NOT NULL DEFAULT 1,
    listed        TEXT[]  NOT NULL DEFAULT '{}'
);

-- 已存在的库补列（CREATE IF NOT EXISTS 不会加列）
ALTER TABLE mail_capabilities ADD COLUMN IF NOT EXISTS listed TEXT[] NOT NULL DEFAULT '{}';

CREATE TABLE IF NOT EXISTS mail_labels (
    user_id    UUID NOT NULL,
    name       TEXT NOT NULL,
    tone       TEXT NOT NULL DEFAULT 'clay',
    created_at BIGINT NOT NULL,
    PRIMARY KEY (user_id, name)
);

CREATE TABLE IF NOT EXISTS mail_label_links (
    user_id     UUID NOT NULL,
    message_key TEXT NOT NULL,
    label       TEXT NOT NULL,
    created_at  BIGINT NOT NULL,
    PRIMARY KEY (user_id, message_key, label)
);

CREATE TABLE IF NOT EXISTS mail_archive_marks (
    user_id     UUID NOT NULL,
    message_key TEXT NOT NULL,
    created_at  BIGINT NOT NULL,
    PRIMARY KEY (user_id, message_key)
);

CREATE TABLE IF NOT EXISTS mail_folder_role_audit (
    id        BIGSERIAL PRIMARY KEY,
    user_id   UUID NOT NULL,
    role      TEXT NOT NULL,
    old_value TEXT,
    new_value TEXT,
    actor     UUID,
    at        BIGINT NOT NULL
);

CREATE INDEX IF NOT EXISTS mail_folder_role_audit_user_at
    ON mail_folder_role_audit (user_id, at DESC);
"#;

const MAX_MAILBOX_LEN: usize = 255;

/// 单个角色的当前归属
#[derive(Debug, Clone, Serialize)]
pub struct RoleView {
    pub role: String,
    /// None = 服务器上没有对应文件夹
    pub mailbox: Option<String>,
    /// manual | auto | none
    pub source: String,
    /// 手动指定的文件夹已 SELECT 失败，等待重新探测
    pub stale: bool,
}

/// 管理端「文件夹映射」抽屉的数据
#[derive(Debug, Clone, Serialize)]
pub struct FolderConfigView {
    pub user_id: Uuid,
    pub roles: Vec<RoleView>,
    /// 上次探测时 LIST 到的文件夹，供下拉选择
    pub listed: Vec<String>,
    pub can_move: bool,
    pub can_uidplus: bool,
    pub probed_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct FolderOverride {
    #[serde(default)]
    pub sent: Option<String>,
    #[serde(default)]
    pub drafts: Option<String>,
    #[serde(default)]
    pub trash: Option<String>,
    #[serde(default)]
    pub archive: Option<String>,
}

impl FolderOverride {
    pub fn entries(&self) -> Vec<(&'static str, &str)> {
        let mut out = Vec::new();
        for (role, value) in [
            ("sent", &self.sent),
            ("drafts", &self.drafts),
            ("trash", &self.trash),
            ("archive", &self.archive),
        ] {
            if let Some(v) = value.as_deref() {
                out.push((role, v));
            }
        }
        out
    }
}

pub struct FolderRoleStore {
    pool: PgPool,
}

impl FolderRoleStore {
    pub async fn connect(url: &str, max_connections: u32) -> anyhow::Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await?;
        sqlx::raw_sql(SCHEMA).execute(&pool).await?;
        tracing::info!("邮件文件夹角色 / 标签表结构已就绪");
        Ok(Self { pool })
    }

    /// 只读 manual 覆盖（auto 由探测结果代表，不必读）
    pub async fn manual_roles(&self, user: Uuid) -> MailResult<Vec<(String, String)>> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT role, mailbox FROM mail_folder_roles WHERE user_id = $1 AND source = 'manual'",
        )
        .bind(user)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows)
    }

    /// 把自动探测结果落库。**不覆盖 manual 行**，manual 优先。
    pub async fn save_discovery(&self, user: Uuid, d: &FolderDiscovery) -> MailResult<()> {
        let now = chrono::Utc::now().timestamp_millis();
        for (role, mailbox) in [
            ("sent", &d.sent),
            ("drafts", &d.drafts),
            ("trash", &d.trash),
            ("archive", &d.archive),
        ] {
            match mailbox {
                Some(name) => {
                    sqlx::query(
                        "INSERT INTO mail_folder_roles \
                         (user_id, role, mailbox, source, stale, updated_at) \
                         VALUES ($1, $2, $3, 'auto', FALSE, $4) \
                         ON CONFLICT (user_id, role) DO UPDATE \
                         SET mailbox = EXCLUDED.mailbox, stale = FALSE, updated_at = EXCLUDED.updated_at \
                         WHERE mail_folder_roles.source = 'auto'",
                    )
                    .bind(user)
                    .bind(role)
                    .bind(name)
                    .bind(now)
                    .execute(&self.pool)
                    .await
                    .map_err(db_err)?;
                }
                None => {
                    // 服务器上确实没有该文件夹：清掉过期的 auto 记录，manual 保留
                    sqlx::query(
                        "DELETE FROM mail_folder_roles \
                         WHERE user_id = $1 AND role = $2 AND source = 'auto'",
                    )
                    .bind(user)
                    .bind(role)
                    .execute(&self.pool)
                    .await
                    .map_err(db_err)?;
                }
            }
        }

        sqlx::query(
            "INSERT INTO mail_capabilities \
             (user_id, can_move, can_uidplus, probed_at, listed) VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (user_id) DO UPDATE \
             SET can_move = EXCLUDED.can_move, can_uidplus = EXCLUDED.can_uidplus, \
                 probed_at = EXCLUDED.probed_at, listed = EXCLUDED.listed",
        )
        .bind(user)
        .bind(d.can_move)
        .bind(d.can_uidplus)
        .bind(now)
        .bind(&d.listed)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    /// 管理端手动指定角色 → 文件夹（写 manual + 审计）
    pub async fn set_manual(
        &self,
        user: Uuid,
        role: &str,
        mailbox: &str,
        actor: Uuid,
    ) -> MailResult<()> {
        validate_role(role)?;
        validate_mailbox(mailbox)?;
        let old = self.current_mailbox(user, role).await?;
        let now = chrono::Utc::now().timestamp_millis();

        sqlx::query(
            "INSERT INTO mail_folder_roles \
             (user_id, role, mailbox, source, stale, updated_by, updated_at) \
             VALUES ($1, $2, $3, 'manual', FALSE, $4, $5) \
             ON CONFLICT (user_id, role) DO UPDATE \
             SET mailbox = EXCLUDED.mailbox, source = 'manual', stale = FALSE, \
                 updated_by = EXCLUDED.updated_by, updated_at = EXCLUDED.updated_at",
        )
        .bind(user)
        .bind(role)
        .bind(mailbox)
        .bind(actor)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        self.audit(user, role, old.as_deref(), Some(mailbox), actor)
            .await
    }

    /// 恢复自动：删除 manual 行，下次探测重新填 auto
    pub async fn clear_manual(&self, user: Uuid, role: &str, actor: Uuid) -> MailResult<bool> {
        validate_role(role)?;
        let old = self.current_mailbox(user, role).await?;
        let deleted = sqlx::query(
            "DELETE FROM mail_folder_roles \
             WHERE user_id = $1 AND role = $2 AND source = 'manual'",
        )
        .bind(user)
        .bind(role)
        .execute(&self.pool)
        .await
        .map_err(db_err)?
        .rows_affected()
            > 0;
        if deleted {
            self.audit(user, role, old.as_deref(), None, actor).await?;
        }
        Ok(deleted)
    }

    /// 管理端读取当前配置（只读 PG，不连 IMAP）
    pub async fn config_view(&self, user: Uuid) -> MailResult<FolderConfigView> {
        let rows: Vec<(String, String, String, bool)> = sqlx::query_as(
            "SELECT role, mailbox, source, stale FROM mail_folder_roles WHERE user_id = $1",
        )
        .bind(user)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let caps: Option<(bool, bool, i64, Vec<String>)> = sqlx::query_as(
            "SELECT can_move, can_uidplus, probed_at, listed FROM mail_capabilities WHERE user_id = $1",
        )
        .bind(user)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;

        let roles = ROLES
            .iter()
            .map(|role| {
                let hit = rows.iter().find(|(r, _, _, _)| r == role);
                match hit {
                    Some((_, mailbox, source, stale)) => RoleView {
                        role: (*role).to_string(),
                        mailbox: Some(mailbox.clone()),
                        source: source.clone(),
                        stale: *stale,
                    },
                    None => RoleView {
                        role: (*role).to_string(),
                        mailbox: None,
                        source: "none".into(),
                        stale: false,
                    },
                }
            })
            .collect();

        Ok(FolderConfigView {
            user_id: user,
            roles,
            listed: caps.as_ref().map(|c| c.3.clone()).unwrap_or_default(),
            can_move: caps.as_ref().is_some_and(|c| c.0),
            can_uidplus: caps.as_ref().is_some_and(|c| c.1),
            probed_at: caps.map(|c| c.2),
        })
    }

    /// 手动指定失效（SELECT 失败）时打 stale，管理端能看到
    pub async fn mark_stale(&self, user: Uuid, role: &str) -> MailResult<()> {
        sqlx::query(
            "UPDATE mail_folder_roles SET stale = TRUE WHERE user_id = $1 AND role = $2",
        )
        .bind(user)
        .bind(role)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    /// 归档角色当前映射到的文件夹（`None` = 服务器没有归档文件夹，功能需降级到数据库）
    pub async fn archive_mailbox(&self, user: Uuid) -> MailResult<Option<String>> {
        self.current_mailbox(user, "archive").await
    }

    /// 归档角色映射及是否已被标记失效（管理端手动指定的文件夹 SELECT 失败）
    pub async fn archive_role(&self, user: Uuid) -> MailResult<Option<(String, bool)>> {
        let row: Option<(String, bool)> = sqlx::query_as(
            "SELECT mailbox, stale FROM mail_folder_roles WHERE user_id = $1 AND role = 'archive'",
        )
        .bind(user)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row)
    }

    /// 该账号是否已探测过文件夹能力（避免每次列表都连 IMAP 重探）
    pub async fn has_probe(&self, user: Uuid) -> MailResult<bool> {
        let row: Option<(i64,)> =
            sqlx::query_as("SELECT probed_at FROM mail_capabilities WHERE user_id = $1")
                .bind(user)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
        Ok(row.is_some())
    }

    /// 该用户所有「已归档」邮件的稳定标识
    pub async fn archived_keys(&self, user: Uuid) -> MailResult<std::collections::HashSet<String>> {
        let rows: Vec<(String,)> =
            sqlx::query_as("SELECT message_key FROM mail_archive_marks WHERE user_id = $1")
                .bind(user)
                .fetch_all(&self.pool)
                .await
                .map_err(db_err)?;
        Ok(rows.into_iter().map(|r| r.0).collect())
    }

    /// 单封邮件是否已归档
    pub async fn is_archived(&self, user: Uuid, key: &str) -> MailResult<bool> {
        let row: Option<(String,)> = sqlx::query_as(
            "SELECT message_key FROM mail_archive_marks WHERE user_id = $1 AND message_key = $2",
        )
        .bind(user)
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.is_some())
    }

    /// 写入/清除归档标记（服务器没有归档文件夹时的唯一事实来源）
    pub async fn set_archived(&self, user: Uuid, key: &str, archived: bool) -> MailResult<()> {
        if archived {
            sqlx::query(
                "INSERT INTO mail_archive_marks (user_id, message_key, created_at) \
                 VALUES ($1, $2, $3) ON CONFLICT (user_id, message_key) DO NOTHING",
            )
            .bind(user)
            .bind(key)
            .bind(chrono::Utc::now().timestamp_millis())
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        } else {
            sqlx::query(
                "DELETE FROM mail_archive_marks WHERE user_id = $1 AND message_key = $2",
            )
            .bind(user)
            .bind(key)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        Ok(())
    }

    async fn current_mailbox(&self, user: Uuid, role: &str) -> MailResult<Option<String>> {
        let row: Option<(String,)> = sqlx::query_as(
            "SELECT mailbox FROM mail_folder_roles WHERE user_id = $1 AND role = $2",
        )
        .bind(user)
        .bind(role)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(|r| r.0))
    }

    async fn audit(
        &self,
        user: Uuid,
        role: &str,
        old: Option<&str>,
        new: Option<&str>,
        actor: Uuid,
    ) -> MailResult<()> {
        sqlx::query(
            "INSERT INTO mail_folder_role_audit (user_id, role, old_value, new_value, actor, at) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(user)
        .bind(role)
        .bind(old)
        .bind(new)
        .bind(actor)
        .bind(chrono::Utc::now().timestamp_millis())
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }
}

fn validate_role(role: &str) -> MailResult<()> {
    if ROLES.contains(&role) {
        Ok(())
    } else {
        Err(MailError::Invalid(format!(
            "角色无效（可选：{}）",
            ROLES.join(" / ")
        )))
    }
}

fn validate_mailbox(mailbox: &str) -> MailResult<()> {
    let m = mailbox.trim();
    if m.is_empty() {
        return Err(MailError::Invalid("文件夹名不能为空".into()));
    }
    if m.len() > MAX_MAILBOX_LEN {
        return Err(MailError::Invalid("文件夹名过长".into()));
    }
    if m.contains('\r') || m.contains('\n') || m.contains('\0') {
        return Err(MailError::Invalid("文件夹名包含非法字符".into()));
    }
    Ok(())
}

fn db_err(e: sqlx::Error) -> MailError {
    MailError::Backend(format!("数据库错误: {e}"))
}
