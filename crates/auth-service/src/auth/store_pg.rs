//! PostgreSQL 版 UserStore（sqlx）
//!
//! 表：users（目录 + 加密种子列 totp_secret_enc + 本地账号凭据列）
//! 集成测试门控：环境变量 `EIM_TEST_DATABASE_URL`（与 im-service 共用或分库均可）

use crate::auth::crypto::SeedCipher;
use crate::auth::store::{
    fetch_ldap_snapshot, merge_ldap_profile, pause_bulk_absence, LdapSyncReport, StoredUser,
    UserStore, UserStoreError,
};
use crate::auth::{AuthProvider, LdapIdentity, UserProfile};
use async_trait::async_trait;
use protocol::api::AdminUserPatch;
use protocol::api::{UserSource, UserStatus};
use sqlx::postgres::PgPool;
use uuid::Uuid;

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS users (
    id              UUID PRIMARY KEY,
    username        TEXT NOT NULL UNIQUE,
    display_name    TEXT NOT NULL DEFAULT '',
    department      TEXT NOT NULL DEFAULT '',
    roles           JSONB NOT NULL DEFAULT '[]',
    source          TEXT NOT NULL DEFAULT 'ldap',
    status          TEXT NOT NULL DEFAULT 'active',
    mfa_required    BOOLEAN,
    password_hash   TEXT,
    totp_secret_enc TEXT,
    totp_confirmed  BOOLEAN NOT NULL DEFAULT FALSE,
    created_at      BIGINT NOT NULL,
    updated_at      BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_users_username ON users (username);
-- 存量库迁移（幂等）：本地账号字段
ALTER TABLE users ADD COLUMN IF NOT EXISTS source TEXT NOT NULL DEFAULT 'ldap';
ALTER TABLE users ADD COLUMN IF NOT EXISTS status TEXT NOT NULL DEFAULT 'active';
ALTER TABLE users ADD COLUMN IF NOT EXISTS password_hash TEXT;
-- 存量库迁移（幂等）：动码令按用户策略（NULL = 跟随全局）
ALTER TABLE users ADD COLUMN IF NOT EXISTS mfa_required BOOLEAN;
-- 存量库迁移（幂等）：动码令绑定提醒计数
ALTER TABLE users ADD COLUMN IF NOT EXISTS mfa_bind_prompts INT NOT NULL DEFAULT 0;
-- 存量库迁移（幂等）：用户自助资料（昵称之外的常规个人信息 + 头像）
ALTER TABLE users ADD COLUMN IF NOT EXISTS gender TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN IF NOT EXISTS birthday TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN IF NOT EXISTS phone TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN IF NOT EXISTS landline TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN IF NOT EXISTS email TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN IF NOT EXISTS title TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN IF NOT EXISTS bio TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN IF NOT EXISTS avatar TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN IF NOT EXISTS avatar_color TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN IF NOT EXISTS ldap_directory TEXT;
ALTER TABLE users ADD COLUMN IF NOT EXISTS ldap_object_id UUID;
ALTER TABLE users ADD COLUMN IF NOT EXISTS ldap_disabled BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE users ADD COLUMN IF NOT EXISTS ldap_missing_runs INT NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN IF NOT EXISTS ldap_revoked_at BIGINT NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN IF NOT EXISTS ldap_revoke_pending BOOLEAN NOT NULL DEFAULT FALSE;
CREATE UNIQUE INDEX IF NOT EXISTS idx_users_ldap_identity ON users (ldap_directory, ldap_object_id);
CREATE INDEX IF NOT EXISTS idx_users_username_lower ON users (lower(username));
CREATE INDEX IF NOT EXISTS idx_users_ldap_revocations ON users (id) WHERE ldap_revoke_pending;
CREATE TABLE IF NOT EXISTS auth_ldap_sync_status (
    id INT PRIMARY KEY,
    report JSONB NOT NULL
);
"#;

/// 迁移 v2：密码变更时间（拒绝变更前签发的 refresh token）
const MIGRATION_V2_PASSWORD_CHANGED_AT: &str =
    "ALTER TABLE users ADD COLUMN IF NOT EXISTS password_changed_at BIGINT NOT NULL DEFAULT 0;";

/// 迁移 v3：LDAP 人员目录同步与身份绑定字段（存量库基线 v1 已登记，需单独补列）
const MIGRATION_V3_LDAP_DIRECTORY: &str = r#"
ALTER TABLE users ADD COLUMN IF NOT EXISTS ldap_directory TEXT;
ALTER TABLE users ADD COLUMN IF NOT EXISTS ldap_object_id UUID;
ALTER TABLE users ADD COLUMN IF NOT EXISTS ldap_disabled BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE users ADD COLUMN IF NOT EXISTS ldap_missing_runs INT NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN IF NOT EXISTS ldap_revoked_at BIGINT NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN IF NOT EXISTS ldap_revoke_pending BOOLEAN NOT NULL DEFAULT FALSE;
CREATE UNIQUE INDEX IF NOT EXISTS idx_users_ldap_identity ON users (ldap_directory, ldap_object_id);
CREATE INDEX IF NOT EXISTS idx_users_username_lower ON users (lower(username));
CREATE INDEX IF NOT EXISTS idx_users_ldap_revocations ON users (id) WHERE ldap_revoke_pending;
CREATE TABLE IF NOT EXISTS auth_ldap_sync_status (
    id INT PRIMARY KEY,
    report JSONB NOT NULL
);
"#;

/// 迁移 v5：动码令种子确认标记（未确认种子不得视为已绑定）
const MIGRATION_V5_TOTP_CONFIRMED: &str = r#"
ALTER TABLE users ADD COLUMN IF NOT EXISTS totp_confirmed BOOLEAN NOT NULL DEFAULT FALSE;
UPDATE users SET totp_confirmed = TRUE WHERE totp_secret_enc IS NOT NULL AND totp_secret_enc <> '';
"#;

/// SELECT 列清单（UserRow 字段顺序与之对应）
const MIGRATION_V4_ADMIN_BOOTSTRAP: &str = r#"
CREATE TABLE IF NOT EXISTS auth_admin_bootstrap (
    singleton BOOLEAN PRIMARY KEY CHECK (singleton)
);
INSERT INTO auth_admin_bootstrap (singleton)
SELECT TRUE WHERE EXISTS (SELECT 1 FROM users WHERE roles @> '["admin"]'::jsonb)
ON CONFLICT DO NOTHING;
"#;

const ADMIN_BOOTSTRAP_COMPLETE_SQL: &str = r#"
    SELECT EXISTS(SELECT 1 FROM auth_admin_bootstrap) OR EXISTS(
        SELECT 1 FROM users WHERE roles @> '["admin"]'::jsonb
    )
"#;

const USER_COLS: &str = "id, username, display_name, department, roles, source, status, mfa_required, mfa_bind_prompts, password_hash, gender, birthday, phone, landline, email, title, bio, avatar, avatar_color, created_at, updated_at, ldap_directory, ldap_object_id, ldap_disabled, ldap_missing_runs, ldap_revoked_at, ldap_revoke_pending, password_changed_at";

#[derive(sqlx::FromRow)]
struct UserRow {
    id: Uuid,
    username: String,
    display_name: String,
    department: String,
    roles: serde_json::Value,
    source: String,
    status: String,
    mfa_required: Option<bool>,
    mfa_bind_prompts: i32,
    password_hash: Option<String>,
    gender: String,
    birthday: String,
    phone: String,
    landline: String,
    email: String,
    title: String,
    bio: String,
    avatar: String,
    avatar_color: String,
    created_at: i64,
    updated_at: i64,
    ldap_directory: Option<String>,
    ldap_object_id: Option<Uuid>,
    ldap_disabled: bool,
    ldap_missing_runs: i32,
    ldap_revoked_at: i64,
    ldap_revoke_pending: bool,
    password_changed_at: i64,
}

impl TryFrom<UserRow> for StoredUser {
    type Error = UserStoreError;
    fn try_from(r: UserRow) -> Result<Self, Self::Error> {
        let roles = serde_json::from_value(r.roles)
            .map_err(|e| UserStoreError::Backend(format!("roles 解析失败: {e}")))?;
        let source = serde_json::from_value(serde_json::Value::String(r.source))
            .map_err(|e| UserStoreError::Backend(format!("source 解析失败: {e}")))?;
        let status = serde_json::from_value(serde_json::Value::String(r.status))
            .map_err(|e| UserStoreError::Backend(format!("status 解析失败: {e}")))?;
        Ok(StoredUser {
            id: r.id,
            username: r.username,
            display_name: r.display_name,
            department: r.department,
            roles,
            source,
            status,
            ldap: r
                .ldap_directory
                .zip(r.ldap_object_id)
                .map(|(directory, object_id)| LdapIdentity {
                    directory,
                    object_id,
                    disabled: r.ldap_disabled,
                }),
            ldap_missing_runs: r.ldap_missing_runs,
            ldap_revoked_at: r.ldap_revoked_at,
            ldap_revoke_pending: r.ldap_revoke_pending,
            mfa_required: r.mfa_required,
            mfa_bind_prompts: r.mfa_bind_prompts.max(0) as u32,
            password_hash: r.password_hash,
            password_changed_at: r.password_changed_at,
            gender: r.gender,
            birthday: r.birthday,
            phone: r.phone,
            landline: r.landline,
            email: r.email,
            title: r.title,
            bio: r.bio,
            avatar: r.avatar,
            avatar_color: r.avatar_color,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

pub struct PgUserStore {
    pool: PgPool,
    cipher: SeedCipher,
}

/// TEXT 列写入裸值（不能用 serde_json::Value，否则会带引号存成 `"ldap"`）
fn source_str(s: UserSource) -> &'static str {
    match s {
        UserSource::Ldap => "ldap",
        UserSource::Local => "local",
    }
}

fn status_str(s: UserStatus) -> &'static str {
    match s {
        UserStatus::Active => "active",
        UserStatus::Disabled => "disabled",
        UserStatus::Pending => "pending",
    }
}

fn backend_err<E: std::fmt::Display>(e: E) -> UserStoreError {
    UserStoreError::Backend(e.to_string())
}

impl PgUserStore {
    /// 连接数据库并初始化表结构
    pub async fn connect(
        url: &str,
        max_connections: u32,
        cipher: SeedCipher,
    ) -> anyhow::Result<Self> {
        let pool = common::pg::pg_pool(url, max_connections).await?;
        Self::initialize(pool, cipher).await
    }

    async fn initialize(pool: PgPool, cipher: SeedCipher) -> anyhow::Result<Self> {
        common::pg::apply_migrations(
            &pool,
            "auth-service/auth",
            &[
                common::pg::Migration {
                    version: 1,
                    name: "baseline",
                    sql: SCHEMA,
                },
                common::pg::Migration {
                    version: 2,
                    name: "password_changed_at",
                    sql: MIGRATION_V2_PASSWORD_CHANGED_AT,
                },
                common::pg::Migration {
                    version: 3,
                    name: "ldap_directory",
                    sql: MIGRATION_V3_LDAP_DIRECTORY,
                },
                common::pg::Migration {
                    version: 4,
                    name: "admin_bootstrap",
                    sql: MIGRATION_V4_ADMIN_BOOTSTRAP,
                },
                common::pg::Migration {
                    version: 5,
                    name: "totp_confirmed",
                    sql: MIGRATION_V5_TOTP_CONFIRMED,
                },
            ],
        )
        .await?;
        tracing::info!("PostgreSQL users 表已就绪");
        Ok(Self { pool, cipher })
    }

    /// 清空 users 表（测试/演练用）
    pub async fn reset(&self) -> Result<(), UserStoreError> {
        sqlx::query("DELETE FROM users")
            .execute(&self.pool)
            .await
            .map_err(backend_err)?;
        Ok(())
    }

    async fn create_control_admin(
        &self,
        user: &StoredUser,
        recovery: bool,
    ) -> Result<bool, UserStoreError> {
        let roles = serde_json::to_value(&user.roles)
            .map_err(|e| backend_err(format!("roles 序列化失败: {e}")))?;
        let source = source_str(user.source);
        let status = status_str(user.status);
        let mut tx = self.pool.begin().await.map_err(backend_err)?;
        // 串行化首启引导：多副本并发只会有一个成功
        sqlx::query("SELECT pg_advisory_xact_lock(191615, 5)")
            .fetch_one(&mut *tx)
            .await
            .map_err(backend_err)?;
        lock_ldap_users(&mut tx).await?;
        let initialized = sqlx::query_scalar::<_, bool>(ADMIN_BOOTSTRAP_COMPLETE_SQL)
            .fetch_one(&mut *tx)
            .await
            .map_err(backend_err)?;
        if recovery {
            if !initialized || local_admin_available(&mut tx).await? {
                return Ok(false);
            }
        } else if initialized {
            return Ok(false);
        }
        let taken = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM users WHERE lower(username) = lower($1))",
        )
        .bind(&user.username)
        .fetch_one(&mut *tx)
        .await
        .map_err(backend_err)?;
        if taken {
            return Err(UserStoreError::UsernameTaken(user.username.clone()));
        }
        let now = chrono::Utc::now().timestamp_millis();
        sqlx::query(
            "INSERT INTO users (id, username, display_name, department, roles, source, status, password_hash, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(user.id)
        .bind(&user.username)
        .bind(&user.display_name)
        .bind(&user.department)
        .bind(&roles)
        .bind(source)
        .bind(status)
        .bind(&user.password_hash)
        .bind(user.created_at)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(backend_err)?;
        sqlx::query(
            "INSERT INTO auth_admin_bootstrap (singleton) VALUES (TRUE) ON CONFLICT DO NOTHING",
        )
        .execute(&mut *tx)
        .await
        .map_err(backend_err)?;
        tx.commit().await.map_err(backend_err)?;
        Ok(true)
    }

    async fn fetch_one(&self, sql: &str, id: Uuid) -> Result<Option<StoredUser>, UserStoreError> {
        let row = sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(backend_err)?;
        row.map(StoredUser::try_from).transpose()
    }
}

async fn lock_ldap_users(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
) -> Result<(), UserStoreError> {
    sqlx::query("SELECT pg_advisory_xact_lock(191615, 1)")
        .execute(&mut **tx)
        .await
        .map_err(backend_err)?;
    Ok(())
}

async fn local_admin_available(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
) -> Result<bool, UserStoreError> {
    sqlx::query_scalar(
        r#"SELECT EXISTS (SELECT 1 FROM users
            WHERE status = 'active' AND roles @> '["admin"]'::jsonb
              AND NOT ldap_disabled AND NOT ldap_revoke_pending
              AND source = 'local' AND password_hash <> '')"#,
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(backend_err)
}

async fn apply_ldap_profile(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    profile: &UserProfile,
    authoritative: bool,
) -> Result<(StoredUser, bool), UserStoreError> {
    let ldap = profile
        .ldap
        .as_ref()
        .ok_or_else(|| backend_err("LDAP identity missing"))?;
    let sql = format!(
        "SELECT {USER_COLS} FROM users WHERE
        (ldap_directory = $1 AND ldap_object_id = $2) OR id = $3 OR lower(username) = lower($4)
        FOR UPDATE"
    );
    let rows = sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(&ldap.directory)
        .bind(ldap.object_id)
        .bind(profile.id)
        .bind(&profile.username)
        .fetch_all(&mut **tx)
        .await
        .map_err(backend_err)?;
    let candidates = rows
        .into_iter()
        .map(StoredUser::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    let user = merge_ldap_profile(profile, candidates.iter(), authoritative)?;
    let newly_disabled = user.ldap_revoke_pending
        && candidates
            .iter()
            .find(|old| old.id == user.id)
            .is_none_or(|old| !old.ldap.as_ref().is_some_and(|link| link.disabled));

    let link = user.ldap.as_ref().expect("merged LDAP identity");
    sqlx::query("INSERT INTO users
        (id, username, display_name, department, roles, source, status, created_at, updated_at,
         ldap_directory, ldap_object_id, ldap_disabled, ldap_missing_runs, ldap_revoked_at, ldap_revoke_pending)
        VALUES ($1, $2, $3, $4, $5, 'ldap', 'active', $6, $6, $7, $8, $9, $10, $11, $12)
        ON CONFLICT (id) DO UPDATE SET
           username = EXCLUDED.username, display_name = EXCLUDED.display_name, department = EXCLUDED.department,
           updated_at = EXCLUDED.updated_at, ldap_directory = EXCLUDED.ldap_directory,
           ldap_object_id = EXCLUDED.ldap_object_id, ldap_disabled = EXCLUDED.ldap_disabled,
           ldap_missing_runs = EXCLUDED.ldap_missing_runs, ldap_revoked_at = EXCLUDED.ldap_revoked_at,
           ldap_revoke_pending = EXCLUDED.ldap_revoke_pending")
        .bind(user.id).bind(&user.username).bind(&user.display_name).bind(&user.department)
        .bind(serde_json::to_value(&user.roles).map_err(backend_err)?)
        .bind(user.updated_at).bind(&link.directory).bind(link.object_id).bind(link.disabled)
        .bind(user.ldap_missing_runs).bind(user.ldap_revoked_at).bind(user.ldap_revoke_pending)
        .execute(&mut **tx).await.map_err(backend_err)?;
    Ok((user, newly_disabled))
}

async fn read_sync_report(conn: &mut sqlx::PgConnection) -> Result<LdapSyncReport, UserStoreError> {
    let report = sqlx::query_scalar::<_, sqlx::types::Json<LdapSyncReport>>(
        "SELECT report FROM auth_ldap_sync_status WHERE id = 1",
    )
    .fetch_optional(conn)
    .await
    .map_err(backend_err)?;
    Ok(report.map(|report| report.0).unwrap_or_default())
}

#[async_trait]
impl UserStore for PgUserStore {
    async fn get_by_id(&self, id: Uuid) -> Result<Option<StoredUser>, UserStoreError> {
        let sql = format!("SELECT {USER_COLS} FROM users WHERE id = $1");
        self.fetch_one(&sql, id).await
    }

    async fn get_by_username(&self, username: &str) -> Result<Option<StoredUser>, UserStoreError> {
        let sql = format!("SELECT {USER_COLS} FROM users WHERE username = $1");
        let row = sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(sql.as_str()))
            .bind(username)
            .fetch_optional(&self.pool)
            .await
            .map_err(backend_err)?;
        row.map(StoredUser::try_from).transpose()
    }

    async fn list_all(&self) -> Result<Vec<StoredUser>, UserStoreError> {
        let sql = format!("SELECT {USER_COLS} FROM users ORDER BY username");
        let rows = sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(sql.as_str()))
            .fetch_all(&self.pool)
            .await
            .map_err(backend_err)?;
        rows.into_iter().map(StoredUser::try_from).collect()
    }

    async fn list_page(
        &self,
        limit: i64,
        offset: i64,
        keyword: Option<&str>,
    ) -> Result<(Vec<StoredUser>, i64), UserStoreError> {
        let keyword = keyword.map(|s| s.trim()).filter(|s| !s.is_empty());
        let limit = limit.clamp(1, 500);
        let offset = offset.max(0);
        let (rows, total) = match keyword {
            Some(k) => {
                // ILIKE 通配符转义，关键字按字面匹配
                let pattern = format!(
                    "%{}%",
                    k.replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_")
                );
                let sql = format!(
                    "SELECT {USER_COLS} FROM users \
                     WHERE username ILIKE $1 ESCAPE '\\' OR display_name ILIKE $1 ESCAPE '\\' \
                     ORDER BY username LIMIT $2 OFFSET $3"
                );
                let rows = sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(sql.as_str()))
                    .bind(&pattern)
                    .bind(limit)
                    .bind(offset)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(backend_err)?;
                let total: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM users \
                     WHERE username ILIKE $1 ESCAPE '\\' OR display_name ILIKE $1 ESCAPE '\\'",
                )
                .bind(&pattern)
                .fetch_one(&self.pool)
                .await
                .map_err(backend_err)?;
                (rows, total)
            }
            None => {
                let sql =
                    format!("SELECT {USER_COLS} FROM users ORDER BY username LIMIT $1 OFFSET $2");
                let rows = sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(sql.as_str()))
                    .bind(limit)
                    .bind(offset)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(backend_err)?;
                let total: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
                    .fetch_one(&self.pool)
                    .await
                    .map_err(backend_err)?;
                (rows, total)
            }
        };
        let page = rows
            .into_iter()
            .map(StoredUser::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        Ok((page, total))
    }

    async fn upsert_profile(&self, user: &StoredUser) -> Result<(), UserStoreError> {
        let roles = serde_json::to_value(&user.roles)
            .map_err(|e| backend_err(format!("roles 序列化失败: {e}")))?;
        let source = source_str(user.source);
        let status = status_str(user.status);
        let now = chrono::Utc::now().timestamp_millis();
        // 登录同步路径：冲突时只刷新目录字段，不覆盖 roles/source/status/password_hash
        sqlx::query(
            "INSERT INTO users (id, username, display_name, department, roles, source, status, password_hash, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
             ON CONFLICT (id) DO UPDATE SET \
                username = EXCLUDED.username, \
                display_name = EXCLUDED.display_name, \
                updated_at = EXCLUDED.updated_at",
        )
        .bind(user.id)
        .bind(&user.username)
        .bind(&user.display_name)
        .bind(&user.department)
        .bind(&roles)
        .bind(source)
        .bind(status)
        .bind(&user.password_hash)
        .bind(user.created_at)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(backend_err)?;
        Ok(())
    }

    async fn upsert_ldap(&self, profile: &UserProfile) -> Result<StoredUser, UserStoreError> {
        let mut tx = self.pool.begin().await.map_err(backend_err)?;
        lock_ldap_users(&mut tx).await?;
        let (user, _) = apply_ldap_profile(&mut tx, profile, false).await?;
        tx.commit().await.map_err(backend_err)?;
        Ok(user)
    }

    async fn run_ldap_sync(
        &self,
        provider: &dyn AuthProvider,
        interval_secs: i64,
        force: bool,
    ) -> Result<bool, UserStoreError> {
        let mut tx = self.pool.begin().await.map_err(backend_err)?;
        let locked = sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_xact_lock(191615, 2)")
            .fetch_one(&mut *tx)
            .await
            .map_err(backend_err)?;
        if !locked {
            return Ok(false);
        }
        let mut report = read_sync_report(&mut tx).await?;
        if !force && !report.due(interval_secs, chrono::Utc::now().timestamp()) {
            return Ok(false);
        }
        report.start();
        match fetch_ldap_snapshot(provider).await {
            Ok(snapshot) => {
                lock_ldap_users(&mut tx).await?;
                let mut applied = 0;
                let mut disabled = 0;
                let mut seen = Vec::with_capacity(snapshot.profiles.len());
                let sync_time = chrono::Utc::now().timestamp_millis();
                for profile in &snapshot.profiles {
                    let link = profile.ldap.as_ref().expect("validated snapshot");
                    seen.push(link.object_id);
                    match apply_ldap_profile(&mut tx, profile, true).await {
                        Ok((_, revoked)) => {
                            applied += 1;
                            disabled += usize::from(revoked);
                        }
                        Err(UserStoreError::UsernameTaken(_)) => {
                            let affected = sqlx::query("UPDATE users
                                SET ldap_disabled = ldap_disabled OR $3, ldap_missing_runs = 0,
                                    ldap_revoked_at = CASE WHEN $3 AND NOT ldap_disabled THEN $4 ELSE ldap_revoked_at END,
                                    ldap_revoke_pending = ldap_revoke_pending OR ($3 AND NOT ldap_disabled)
                                WHERE ldap_directory = $1 AND ldap_object_id = $2
                                RETURNING ldap_revoked_at")
                                .bind(&link.directory).bind(link.object_id).bind(link.disabled)
                                .bind(sync_time)
                                .fetch_optional(&mut *tx).await.map_err(backend_err)?;
                            if affected.is_some_and(|row: sqlx::postgres::PgRow| {
                                use sqlx::Row;
                                row.get::<i64, _>("ldap_revoked_at") == sync_time
                            }) {
                                disabled += 1;
                            }
                        }
                        Err(error) => return Err(error),
                    }
                }

                let (managed, missing): (i64, i64) = sqlx::query_as(
                    "SELECT count(*),
                    count(*) FILTER (WHERE ldap_object_id <> ALL($2))
                    FROM users WHERE ldap_directory = $1 AND NOT ldap_disabled",
                )
                .bind(&snapshot.directory)
                .bind(&seen)
                .fetch_one(&mut *tx)
                .await
                .map_err(backend_err)?;
                report.absence_paused = pause_bulk_absence(managed as usize, missing as usize);
                if !report.absence_paused {
                    let now = chrono::Utc::now().timestamp_millis();
                    let affected = sqlx::query(
                        "UPDATE users
                    SET ldap_disabled = TRUE, ldap_missing_runs = 2,
                        ldap_revoked_at = $3, ldap_revoke_pending = TRUE
                    WHERE ldap_directory = $1 AND ldap_object_id <> ALL($2)
                     AND ldap_missing_runs >= 1 AND NOT ldap_disabled",
                    )
                    .bind(&snapshot.directory)
                    .bind(&seen)
                    .bind(now)
                    .execute(&mut *tx)
                    .await
                    .map_err(backend_err)?;
                    disabled += affected.rows_affected() as usize;
                    sqlx::query("UPDATE users SET ldap_missing_runs = 1
                    WHERE ldap_directory = $1 AND ldap_object_id <> ALL($2) AND ldap_missing_runs = 0")
                    .bind(&snapshot.directory).bind(&seen)
                    .execute(&mut *tx).await.map_err(backend_err)?;
                }
                report.complete(seen.len(), applied, seen.len() - applied, disabled);
            }
            Err(error) => report.error = Some(error),
        }
        report.local_admin_available = Some(local_admin_available(&mut tx).await?);
        sqlx::query(
            "INSERT INTO auth_ldap_sync_status (id, report) VALUES (1, $1)
            ON CONFLICT (id) DO UPDATE SET report = EXCLUDED.report",
        )
        .bind(sqlx::types::Json(report))
        .execute(&mut *tx)
        .await
        .map_err(backend_err)?;
        tx.commit().await.map_err(backend_err)?;
        Ok(true)
    }

    async fn ldap_sync_report(&self) -> Result<LdapSyncReport, UserStoreError> {
        let mut conn = self.pool.acquire().await.map_err(backend_err)?;
        read_sync_report(&mut conn).await
    }

    async fn flush_ldap_revocations(&self) -> Result<(), UserStoreError> {
        let mut tx = self.pool.begin().await.map_err(backend_err)?;
        let locked = sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_xact_lock(191615, 3)")
            .fetch_one(&mut *tx)
            .await
            .map_err(backend_err)?;
        if !locked {
            return Ok(());
        }

        let pending: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM users WHERE ldap_revoke_pending ORDER BY id LIMIT 32 FOR UPDATE SKIP LOCKED",
        ).fetch_all(&mut *tx).await.map_err(backend_err)?;
        let mut error = None;
        for id in pending {
            if let Err(failure) = common::session::try_revoke_user_access(id, 12 * 3600).await {
                error = Some(backend_err(failure));
                break;
            }
            sqlx::query("UPDATE users SET ldap_revoke_pending = FALSE WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(backend_err)?;
        }
        tx.commit().await.map_err(backend_err)?;
        error.map_or(Ok(()), Err)
    }

    async fn create_local(&self, user: &StoredUser) -> Result<(), UserStoreError> {
        let roles = serde_json::to_value(&user.roles)
            .map_err(|e| backend_err(format!("roles 序列化失败: {e}")))?;
        let source = source_str(user.source);
        let status = status_str(user.status);
        let mut tx = self.pool.begin().await.map_err(backend_err)?;
        lock_ldap_users(&mut tx).await?;
        let ldap_collision = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM users WHERE lower(username) = lower($1) AND ldap_object_id IS NOT NULL)",
        ).bind(&user.username).fetch_one(&mut *tx).await.map_err(backend_err)?;
        if ldap_collision {
            return Err(UserStoreError::UsernameTaken(user.username.clone()));
        }
        let now = chrono::Utc::now().timestamp_millis();
        // username 唯一约束冲突 → DO NOTHING → 0 行 → UsernameTaken
        let affected = sqlx::query(
            "INSERT INTO users (id, username, display_name, department, roles, source, status, password_hash, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
             ON CONFLICT (username) DO NOTHING",
        )
        .bind(user.id)
        .bind(&user.username)
        .bind(&user.display_name)
        .bind(&user.department)
        .bind(&roles)
        .bind(source)
        .bind(status)
        .bind(&user.password_hash)
        .bind(user.created_at)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(backend_err)?
        .rows_affected();
        if affected == 0 {
            return Err(UserStoreError::UsernameTaken(user.username.clone()));
        }
        tx.commit().await.map_err(backend_err)?;
        Ok(())
    }

    async fn admin_bootstrap_complete(&self) -> Result<bool, UserStoreError> {
        sqlx::query_scalar(ADMIN_BOOTSTRAP_COMPLETE_SQL)
            .fetch_one(&self.pool)
            .await
            .map_err(backend_err)
    }

    async fn create_first_admin(&self, user: &StoredUser) -> Result<bool, UserStoreError> {
        self.create_control_admin(user, false).await
    }

    async fn create_recovery_admin(&self, user: &StoredUser) -> Result<bool, UserStoreError> {
        self.create_control_admin(user, true).await
    }

    async fn apply_admin_patch(
        &self,
        id: Uuid,
        patch: &AdminUserPatch,
    ) -> Result<Option<StoredUser>, UserStoreError> {
        let mut tx = self.pool.begin().await.map_err(backend_err)?;
        common::pg::schema_read_guard(&mut tx)
            .await
            .map_err(backend_err)?;
        if super::store::removes_admin_access(patch) {
            lock_ldap_users(&mut tx).await?;
            let remaining = sqlx::query_as::<_, (bool, bool)>(
                r#"WITH active_admins AS (
                    SELECT id, (source = 'local' AND COALESCE(password_hash <> '', FALSE)) AS local
                    FROM users WHERE roles @> '["admin"]'::jsonb AND status = 'active'
                      AND NOT ldap_disabled AND NOT ldap_revoke_pending
                )
                SELECT EXISTS (SELECT 1 FROM active_admins WHERE id <> $1),
                       NOT target.local OR EXISTS (SELECT 1 FROM active_admins WHERE id <> $1 AND local)
                FROM active_admins target WHERE target.id = $1"#,
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(backend_err)?;
            match remaining {
                Some((false, _)) => return Err(UserStoreError::LastAdministrator),
                Some((true, false)) => return Err(UserStoreError::LastLocalAdministrator),
                _ => {}
            }
        }
        let status = patch
            .status
            .map(serde_json::to_value)
            .transpose()
            .map_err(|e| backend_err(format!("status 序列化失败: {e}")))?
            .and_then(|v| v.as_str().map(|s| s.to_string()));
        let roles = patch
            .roles
            .as_ref()
            .map(serde_json::to_value)
            .transpose()
            .map_err(|e| backend_err(format!("roles 序列化失败: {e}")))?;
        let now = chrono::Utc::now().timestamp_millis();
        // COALESCE(NULL) = 保留原值；None 与 Some(空列表) 语义可区分。
        // mfa_required：字段存在时直接赋值（follow → SQL NULL = 恢复跟随全局）；缺省则不触碰该列
        let affected = if let Some(mfa) = patch.mfa_required.map(|m| m.to_override()) {
            sqlx::query(
                "UPDATE users SET \
                    status = COALESCE($2, status), \
                    roles = COALESCE($3, roles), \
                    display_name = COALESCE($4, display_name), \
                    mfa_required = $6, \
                    updated_at = $5 \
                 WHERE id = $1",
            )
            .bind(id)
            .bind(status)
            .bind(roles)
            .bind(&patch.display_name)
            .bind(now)
            .bind(mfa)
            .execute(&mut *tx)
            .await
            .map_err(backend_err)?
            .rows_affected()
        } else {
            sqlx::query(
                "UPDATE users SET \
                    status = COALESCE($2, status), \
                    roles = COALESCE($3, roles), \
                    display_name = COALESCE($4, display_name), \
                    updated_at = $5 \
                 WHERE id = $1",
            )
            .bind(id)
            .bind(status)
            .bind(roles)
            .bind(&patch.display_name)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(backend_err)?
            .rows_affected()
        };
        tx.commit().await.map_err(backend_err)?;
        if affected == 0 {
            return Ok(None);
        }
        let sql = format!("SELECT {USER_COLS} FROM users WHERE id = $1");
        self.fetch_one(&sql, id).await
    }

    async fn apply_profile_patch(
        &self,
        id: Uuid,
        patch: &crate::auth::store::ProfilePatch,
    ) -> Result<Option<StoredUser>, UserStoreError> {
        // COALESCE(NULL) = 保留原值；Some("") = 显式清空。字段一一对应，静态 SQL。
        let affected = sqlx::query(
            "UPDATE users SET \
                display_name = COALESCE($2, display_name), \
                gender = COALESCE($3, gender), \
                birthday = COALESCE($4, birthday), \
                phone = COALESCE($5, phone), \
                email = COALESCE($6, email), \
                title = COALESCE($7, title), \
                bio = COALESCE($8, bio), \
                avatar = COALESCE($9, avatar), \
                avatar_color = COALESCE($10, avatar_color), \
                landline = COALESCE($11, landline), \
                department = COALESCE($12, department), \
                updated_at = $13 \
             WHERE id = $1",
        )
        .bind(id)
        .bind(&patch.display_name)
        .bind(&patch.gender)
        .bind(&patch.birthday)
        .bind(&patch.phone)
        .bind(&patch.email)
        .bind(&patch.title)
        .bind(&patch.bio)
        .bind(&patch.avatar)
        .bind(&patch.avatar_color)
        .bind(&patch.landline)
        .bind(&patch.department)
        .bind(chrono::Utc::now().timestamp_millis())
        .execute(&self.pool)
        .await
        .map_err(backend_err)?
        .rows_affected();
        if affected == 0 {
            return Ok(None);
        }
        let sql = format!("SELECT {USER_COLS} FROM users WHERE id = $1");
        self.fetch_one(&sql, id).await
    }

    async fn set_password_hash(&self, id: Uuid, hash: &str) -> Result<(), UserStoreError> {
        let now = chrono::Utc::now().timestamp_millis();
        let affected = sqlx::query(
            "UPDATE users SET password_hash = $2, password_changed_at = $3, updated_at = $3 WHERE id = $1",
        )
                .bind(id)
                .bind(hash)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(backend_err)?
                .rows_affected();
        if affected == 0 {
            return Err(UserStoreError::NotFound(id));
        }
        Ok(())
    }

    async fn get_totp_secret(&self, id: Uuid) -> Result<Option<String>, UserStoreError> {
        let enc: Option<String> =
            sqlx::query_scalar("SELECT totp_secret_enc FROM users WHERE id = $1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(backend_err)?
                .flatten();
        match enc {
            Some(e) => self
                .cipher
                .decrypt(id, &e)
                .map(Some)
                .map_err(|err| UserStoreError::SecretUnreadable(err.to_string())),
            None => Ok(None),
        }
    }

    async fn put_totp_secret(&self, id: Uuid, secret: &str) -> Result<(), UserStoreError> {
        let enc = self
            .cipher
            .encrypt(id, secret)
            .map_err(|e| UserStoreError::Backend(e.to_string()))?;
        let now = chrono::Utc::now().timestamp_millis();
        let affected = sqlx::query(
            "UPDATE users SET totp_secret_enc = $2, totp_confirmed = FALSE, updated_at = $3 WHERE id = $1",
        )
        .bind(id)
        .bind(&enc)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(backend_err)?
        .rows_affected();
        if affected == 0 {
            return Err(UserStoreError::NotFound(id));
        }
        Ok(())
    }

    async fn confirm_totp_secret(&self, id: Uuid) -> Result<(), UserStoreError> {
        let now = chrono::Utc::now().timestamp_millis();
        let affected = sqlx::query(
            "UPDATE users SET totp_confirmed = TRUE, updated_at = $2 WHERE id = $1 \
             AND totp_secret_enc IS NOT NULL",
        )
        .bind(id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(backend_err)?
        .rows_affected();
        if affected == 0 {
            return Err(UserStoreError::NotFound(id));
        }
        Ok(())
    }

    async fn totp_secret_confirmed(&self, id: Uuid) -> Result<bool, UserStoreError> {
        let confirmed: Option<bool> =
            sqlx::query_scalar("SELECT totp_confirmed FROM users WHERE id = $1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(backend_err)?;
        confirmed.ok_or(UserStoreError::NotFound(id))
    }

    async fn delete_totp_secret(&self, id: Uuid) -> Result<(), UserStoreError> {
        let now = chrono::Utc::now().timestamp_millis();
        let affected = sqlx::query(
            "UPDATE users SET totp_secret_enc = NULL, totp_confirmed = FALSE, updated_at = $2 WHERE id = $1 \
             AND totp_secret_enc IS NOT NULL",
        )
        .bind(id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(backend_err)?
        .rows_affected();
        if affected == 0 {
            return Err(UserStoreError::NotFound(id));
        }
        Ok(())
    }

    async fn incr_bind_prompts(&self, id: Uuid) -> Result<u32, UserStoreError> {
        let now = chrono::Utc::now().timestamp_millis();
        let row: Option<(i32,)> = sqlx::query_as(
            "UPDATE users SET mfa_bind_prompts = mfa_bind_prompts + 1, updated_at = $2 \
             WHERE id = $1 RETURNING mfa_bind_prompts",
        )
        .bind(id)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(backend_err)?;
        row.map(|(n,)| n.max(0) as u32)
            .ok_or(UserStoreError::NotFound(id))
    }

    async fn reset_bind_prompts(&self, id: Uuid) -> Result<(), UserStoreError> {
        let now = chrono::Utc::now().timestamp_millis();
        let affected =
            sqlx::query("UPDATE users SET mfa_bind_prompts = 0, updated_at = $2 WHERE id = $1")
                .bind(id)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(backend_err)?
                .rows_affected();
        if affected == 0 {
            return Err(UserStoreError::NotFound(id));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use sqlx::postgres::PgConnectOptions;

    // Each test needs a clean bootstrap marker and must leave other integration tests' users alone.
    async fn isolated_admin_store() -> (PgPool, String, PgUserStore) {
        let url = std::env::var("EIM_TEST_DATABASE_URL").expect("isolated database required");
        let database = common::pg::pg_pool(&url, 1).await.unwrap();
        let schema = format!("test_admin_{}", Uuid::new_v4().simple());
        // The schema identifier consists of a fixed prefix and generated hex digits.
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&database)
            .await
            .unwrap();
        let options = url
            .parse::<PgConnectOptions>()
            .unwrap()
            .options([("search_path", schema.as_str())]);
        let pool = common::pg::pool_options(4)
            .connect_with(options)
            .await
            .unwrap();
        let store = PgUserStore::initialize(pool, SeedCipher::random())
            .await
            .unwrap();
        (database, schema, store)
    }

    async fn drop_admin_test_schema(database: PgPool, schema: String, store: PgUserStore) {
        store.pool.close().await;
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
            .execute(&database)
            .await
            .unwrap();
    }

    async fn pg_or_skip() -> Option<PgUserStore> {
        let url = std::env::var("EIM_TEST_DATABASE_URL").ok()?;
        match PgUserStore::connect(&url, 4, SeedCipher::random()).await {
            Ok(s) => {
                s.reset().await.ok()?;
                Some(s)
            }
            Err(e) => {
                eprintln!("跳过 PG 测试：连接失败 {e}");
                None
            }
        }
    }

    fn demo_profile(id: Uuid) -> StoredUser {
        StoredUser {
            id,
            username: format!("pguser-{id}"),
            display_name: "PG User".into(),
            department: "IT".into(),
            roles: vec!["user".into(), "admin".into()],
            source: UserSource::Ldap,
            status: UserStatus::Active,
            ldap: None,
            ldap_missing_runs: 0,
            ldap_revoked_at: 0,
            ldap_revoke_pending: false,
            mfa_required: None,
            mfa_bind_prompts: 0,
            password_hash: None,
            password_changed_at: 0,
            gender: String::new(),
            birthday: String::new(),
            phone: String::new(),
            landline: String::new(),
            email: String::new(),
            title: String::new(),
            bio: String::new(),
            avatar: String::new(),
            avatar_color: String::new(),
            created_at: 1000,
            updated_at: 1000,
        }
    }

    #[tokio::test]
    async fn ldap_lifecycle_postgres() {
        let Some(store) = pg_or_skip().await else {
            return;
        };
        crate::auth::store::ldap_tests::check_ldap_lifecycle(&store).await;
    }

    #[tokio::test]
    async fn ldap_sync_workers_share_database_lock() {
        let Some(store) = pg_or_skip().await else {
            return;
        };
        let mut lock = store.pool.begin().await.unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock(191615, 2)")
            .execute(&mut *lock)
            .await
            .unwrap();
        let provider = crate::auth::store::ldap_tests::Directory {
            profiles: std::sync::Mutex::new(None),
        };
        assert!(!store.run_ldap_sync(&provider, 900, true).await.unwrap());
        lock.rollback().await.unwrap();
        assert!(store.run_ldap_sync(&provider, 900, true).await.unwrap());
    }

    #[tokio::test]
    #[ignore = "requires an isolated EIM_TEST_DATABASE_URL"]
    async fn pg_ldap_admin_recovery() {
        let (database, schema, store) = isolated_admin_store().await;
        crate::auth::store::ldap_tests::check_ldap_admin_recovery(&store).await;
        drop_admin_test_schema(database, schema, store).await;
    }

    #[tokio::test]
    #[ignore = "requires an isolated EIM_TEST_DATABASE_URL"]
    async fn pg_bootstrap_once_and_protect_last_admin() {
        let (database, schema, store) = isolated_admin_store().await;
        let mut first = demo_profile(Uuid::new_v4());
        first.source = UserSource::Local;
        let mut second = demo_profile(Uuid::new_v4());
        second.source = UserSource::Local;
        let (a, b) = tokio::join!(
            store.create_first_admin(&first),
            store.create_first_admin(&second),
        );
        let first_created = a.unwrap();
        assert_ne!(first_created, b.unwrap());
        let admin = if first_created { &first } else { &second };
        for patch in [
            AdminUserPatch {
                status: Some(UserStatus::Disabled),
                roles: None,
                display_name: None,
                mfa_required: None,
            },
            AdminUserPatch {
                status: None,
                roles: Some(vec![]),
                display_name: None,
                mfa_required: None,
            },
        ] {
            let result = store.apply_admin_patch(admin.id, &patch).await;
            assert!(matches!(result, Err(UserStoreError::LastAdministrator)));
        }
        // 模拟恢复后没有账号的历史库，初始化完成标记仍保留。
        store.reset().await.unwrap();
        assert!(store.admin_bootstrap_complete().await.unwrap());
        assert!(!store.create_first_admin(&first).await.unwrap());
        drop_admin_test_schema(database, schema, store).await;
    }

    #[tokio::test]
    async fn pg_profile_roundtrip() {
        let Some(s) = pg_or_skip().await else { return };
        let u = demo_profile(Uuid::new_v4());
        s.upsert_profile(&u).await.unwrap();
        let got = s.get_by_id(u.id).await.unwrap().unwrap();
        assert_eq!(got.username, u.username);
        assert_eq!(got.roles, u.roles);
        let by_name = s.get_by_username(&u.username).await.unwrap().unwrap();
        assert_eq!(by_name.id, u.id);
    }

    #[tokio::test]
    async fn pg_secret_roundtrip_encrypted_at_rest() {
        let Some(url) = std::env::var("EIM_TEST_DATABASE_URL").ok() else {
            eprintln!("跳过 PG 测试：未设置 EIM_TEST_DATABASE_URL");
            return;
        };
        let uid = Uuid::new_v4();
        let secret = "JBSWY3DPEHPK3PXP";
        {
            let s = PgUserStore::connect(&url, 2, SeedCipher::random())
                .await
                .unwrap();
            s.reset().await.unwrap();
            s.upsert_profile(&demo_profile(uid)).await.unwrap();
            s.put_totp_secret(uid, secret).await.unwrap();
            // 库里必须是密文
            let enc: Option<String> =
                sqlx::query_scalar("SELECT totp_secret_enc FROM users WHERE id = $1")
                    .bind(uid)
                    .fetch_one(&s.pool)
                    .await
                    .unwrap();
            assert_ne!(enc.unwrap(), secret, "种子不得明文落库");
        }
        // 模拟重启：新实例 + 固定密钥重写并验证（random 密钥不同无法跨实例解密）
        let cipher =
            SeedCipher::from_base64(&base64::engine::general_purpose::STANDARD.encode([42u8; 32]))
                .unwrap();
        let s2 = PgUserStore::connect(&url, 2, cipher.clone()).await.unwrap();
        s2.put_totp_secret(uid, secret).await.unwrap(); // 用同密钥重写
        assert_eq!(s2.get_totp_secret(uid).await.unwrap().unwrap(), secret);
        // 错误密钥 → 解密失败
        let wrong = SeedCipher::random();
        let s3 = PgUserStore::connect(&url, 2, wrong).await.unwrap();
        assert!(s3.get_totp_secret(uid).await.is_err());
    }

    #[tokio::test]
    async fn pg_secret_requires_existing_user() {
        let Some(s) = pg_or_skip().await else { return };
        assert!(matches!(
            s.put_totp_secret(Uuid::new_v4(), "secret").await,
            Err(UserStoreError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn pg_delete_secret() {
        let Some(s) = pg_or_skip().await else { return };
        let u = demo_profile(Uuid::new_v4());
        s.upsert_profile(&u).await.unwrap();
        s.put_totp_secret(u.id, "secret").await.unwrap();
        s.delete_totp_secret(u.id).await.unwrap();
        assert!(s.get_totp_secret(u.id).await.unwrap().is_none());
        assert!(matches!(
            s.delete_totp_secret(u.id).await,
            Err(UserStoreError::NotFound(_))
        ));
    }
}
