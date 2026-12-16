//! PostgreSQL 存储（事实源）。发布用事务 + 咨询锁强制乐观锁与单 active。
//! 时间统一 unix 秒（BIGINT），避免时区歧义。

use crate::domain::{
    AppDef, AuditRec, Entry, InstanceState, PublishReq, Release, Reload, Sensitivity,
};
use crate::store::{ConfigStore, StoreError, StoreResult};
use async_trait::async_trait;
use serde_json::Value;
use sqlx::postgres::PgPool;
use sqlx::Row;

pub struct PgStore {
    pool: PgPool,
}

const MIGRATIONS: &str = r#"
CREATE TABLE IF NOT EXISTS config_app (
    app_id      TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    enabled     BOOLEAN NOT NULL DEFAULT true
);
CREATE TABLE IF NOT EXISTS config_entry (
    app_id      TEXT NOT NULL,
    env         TEXT NOT NULL,
    key         TEXT NOT NULL,
    value       JSONB NOT NULL,
    group_name  TEXT NOT NULL DEFAULT '',
    reload      TEXT NOT NULL DEFAULT 'hot',
    sensitivity TEXT NOT NULL DEFAULT 'internal',
    updated_by  TEXT NOT NULL DEFAULT 'system',
    updated_at  BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (app_id, env, key)
);
CREATE TABLE IF NOT EXISTS config_release (
    id          BIGSERIAL PRIMARY KEY,
    app_id      TEXT NOT NULL,
    env         TEXT NOT NULL,
    revision    BIGINT NOT NULL,
    snapshot    JSONB NOT NULL,
    source      TEXT NOT NULL DEFAULT 'ui',
    commit_sha  TEXT,
    note        TEXT NOT NULL DEFAULT '',
    created_by  TEXT NOT NULL,
    created_at  BIGINT NOT NULL,
    active      BOOLEAN NOT NULL DEFAULT false,
    UNIQUE (app_id, env, revision)
);
CREATE UNIQUE INDEX IF NOT EXISTS uq_active_release
    ON config_release(app_id, env) WHERE active;
CREATE TABLE IF NOT EXISTS config_audit (
    id      BIGSERIAL PRIMARY KEY,
    app_id  TEXT NOT NULL,
    env     TEXT NOT NULL,
    key     TEXT NOT NULL,
    action  TEXT NOT NULL,
    before  JSONB,
    after   JSONB,
    source  TEXT NOT NULL DEFAULT 'ui',
    actor   TEXT NOT NULL,
    at      BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_audit_lookup ON config_audit(app_id, env, at DESC);
CREATE TABLE IF NOT EXISTS config_instance (
    instance_id  TEXT NOT NULL,
    app_id       TEXT NOT NULL,
    env          TEXT NOT NULL,
    revision     TEXT NOT NULL,
    applied_ok   BOOLEAN NOT NULL DEFAULT true,
    last_error   TEXT,
    heartbeat_at BIGINT NOT NULL,
    PRIMARY KEY (instance_id, app_id)
);
ALTER TABLE config_instance ADD COLUMN IF NOT EXISTS delivery JSONB;
ALTER TABLE config_release ADD COLUMN IF NOT EXISTS targets JSONB;
"#;

fn err(e: sqlx::Error) -> StoreError {
    StoreError::Other(anyhow::anyhow!("数据库错误: {e}"))
}

fn reload_from(s: &str) -> Reload {
    serde_json::from_value(Value::String(s.into())).unwrap_or_default()
}

fn sens_from(s: &str) -> Sensitivity {
    serde_json::from_value(Value::String(s.into())).unwrap_or_default()
}

impl PgStore {
    pub async fn connect(pool: PgPool) -> StoreResult<Self> {
        common::pg::apply_schema(&pool, "config-service", MIGRATIONS)
            .await
            .map_err(err)?;
        Ok(Self { pool })
    }

    fn entry_from_row(r: &sqlx::postgres::PgRow) -> Entry {
        Entry {
            app_id: r.get("app_id"),
            env: r.get("env"),
            key: r.get("key"),
            value: r.get("value"),
            group: r.get("group_name"),
            reload: reload_from(r.get::<String, _>("reload").as_str()),
            sensitivity: sens_from(r.get::<String, _>("sensitivity").as_str()),
            updated_by: r.get("updated_by"),
            updated_at: r.get("updated_at"),
        }
    }

    fn release_from_row(r: &sqlx::postgres::PgRow) -> Release {
        Release {
            targets: r
                .get::<Option<sqlx::types::Json<_>>, _>("targets")
                .map(|v| v.0),
            id: r.get("id"),
            app_id: r.get("app_id"),
            env: r.get("env"),
            revision: r.get("revision"),
            snapshot: serde_json::from_value(r.get::<Value, _>("snapshot")).unwrap_or_default(),
            source: r.get("source"),
            commit_sha: r.get("commit_sha"),
            note: r.get("note"),
            created_by: r.get("created_by"),
            created_at: r.get("created_at"),
            active: r.get("active"),
        }
    }
}

#[async_trait]
impl ConfigStore for PgStore {
    async fn seed_apps(&self, apps: Vec<AppDef>) -> StoreResult<()> {
        for a in apps {
            sqlx::query(
                "INSERT INTO config_app(app_id,name,description,enabled) VALUES($1,$2,$3,$4)
                 ON CONFLICT (app_id) DO NOTHING",
            )
            .bind(&a.app_id)
            .bind(&a.name)
            .bind(&a.description)
            .bind(a.enabled)
            .execute(&self.pool)
            .await
            .map_err(err)?;
        }
        Ok(())
    }

    async fn list_apps(&self) -> StoreResult<Vec<AppDef>> {
        let rows =
            sqlx::query("SELECT app_id,name,description,enabled FROM config_app ORDER BY app_id")
                .fetch_all(&self.pool)
                .await
                .map_err(err)?;
        Ok(rows
            .iter()
            .map(|r| AppDef {
                app_id: r.get("app_id"),
                name: r.get("name"),
                description: r.get("description"),
                enabled: r.get("enabled"),
            })
            .collect())
    }

    async fn list_entries(&self, app: &str, env: &str) -> StoreResult<Vec<Entry>> {
        let rows =
            sqlx::query("SELECT * FROM config_entry WHERE app_id=$1 AND env=$2 ORDER BY key")
                .bind(app)
                .bind(env)
                .fetch_all(&self.pool)
                .await
                .map_err(err)?;
        Ok(rows.iter().map(Self::entry_from_row).collect())
    }

    async fn upsert_entry(&self, e: Entry) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO config_entry(app_id,env,key,value,group_name,reload,sensitivity,updated_by,updated_at)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)
             ON CONFLICT (app_id,env,key) DO UPDATE SET
               value=EXCLUDED.value, group_name=EXCLUDED.group_name, reload=EXCLUDED.reload,
               sensitivity=EXCLUDED.sensitivity, updated_by=EXCLUDED.updated_by, updated_at=EXCLUDED.updated_at",
        )
        .bind(&e.app_id).bind(&e.env).bind(&e.key).bind(&e.value).bind(&e.group)
        .bind(serde_json::to_value(e.reload).unwrap_or_default().as_str().unwrap_or("hot").to_string())
        .bind(serde_json::to_value(e.sensitivity).unwrap_or_default().as_str().unwrap_or("internal").to_string())
        .bind(&e.updated_by).bind(e.updated_at)
        .execute(&self.pool).await.map_err(err)?;
        Ok(())
    }

    async fn delete_entry(&self, app: &str, env: &str, key: &str) -> StoreResult<bool> {
        let r = sqlx::query("DELETE FROM config_entry WHERE app_id=$1 AND env=$2 AND key=$3")
            .bind(app)
            .bind(env)
            .bind(key)
            .execute(&self.pool)
            .await
            .map_err(err)?;
        Ok(r.rows_affected() > 0)
    }

    async fn active_release(&self, app: &str, env: &str) -> StoreResult<Option<Release>> {
        let row = sqlx::query("SELECT * FROM config_release WHERE app_id=$1 AND env=$2 AND active")
            .bind(app)
            .bind(env)
            .fetch_optional(&self.pool)
            .await
            .map_err(err)?;
        Ok(row.as_ref().map(Self::release_from_row))
    }

    async fn get_release(
        &self,
        app: &str,
        env: &str,
        revision: i64,
    ) -> StoreResult<Option<Release>> {
        let row =
            sqlx::query("SELECT * FROM config_release WHERE app_id=$1 AND env=$2 AND revision=$3")
                .bind(app)
                .bind(env)
                .bind(revision)
                .fetch_optional(&self.pool)
                .await
                .map_err(err)?;
        Ok(row.as_ref().map(Self::release_from_row))
    }

    async fn list_releases(&self, app: &str, env: &str) -> StoreResult<Vec<Release>> {
        let rows = sqlx::query(
            "SELECT * FROM config_release WHERE app_id=$1 AND env=$2 ORDER BY revision DESC",
        )
        .bind(app)
        .bind(env)
        .fetch_all(&self.pool)
        .await
        .map_err(err)?;
        Ok(rows.iter().map(Self::release_from_row).collect())
    }

    async fn publish(&self, req: PublishReq) -> StoreResult<Release> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        common::pg::schema_read_guard(&mut tx).await.map_err(err)?;
        // 同一 app+env 的发布串行化（咨询锁随事务释放）
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
            .bind(format!("{}|{}", req.app_id, req.env))
            .execute(&mut *tx)
            .await
            .map_err(err)?;
        let cur: Option<i64> = sqlx::query(
            "SELECT revision FROM config_release WHERE app_id=$1 AND env=$2 AND active",
        )
        .bind(&req.app_id)
        .bind(&req.env)
        .fetch_optional(&mut *tx)
        .await
        .map_err(err)?
        .map(|r| r.get("revision"));
        let cur_rev = cur.unwrap_or(0);
        if let Some(base) = req.base_revision {
            if base != cur_rev {
                return Err(StoreError::Conflict);
            }
        }
        sqlx::query("UPDATE config_release SET active=false WHERE app_id=$1 AND env=$2 AND active")
            .bind(&req.app_id)
            .bind(&req.env)
            .execute(&mut *tx)
            .await
            .map_err(err)?;
        let row = sqlx::query(
            "INSERT INTO config_release(app_id,env,revision,snapshot,source,commit_sha,note,created_by,created_at,active,targets)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,true,
             COALESCE((SELECT jsonb_object_agg(instance_id, 'null'::jsonb) FROM config_instance
              WHERE app_id=$1 AND env=$2 AND heartbeat_at >= $9::bigint-60),'{}'::jsonb)) RETURNING *",
        )
        .bind(&req.app_id).bind(&req.env).bind(cur_rev + 1)
        .bind(Value::Object(req.snapshot.clone().into_iter().collect()))
        .bind(&req.source).bind(&req.commit_sha).bind(&req.note).bind(&req.actor)
        .bind(crate::domain::now_secs())
        .fetch_one(&mut *tx).await.map_err(err)?;
        tx.commit().await.map_err(err)?;
        Ok(Self::release_from_row(&row))
    }

    async fn append_audit(&self, rec: AuditRec) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO config_audit(app_id,env,key,action,before,after,source,actor,at)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        )
        .bind(&rec.app_id)
        .bind(&rec.env)
        .bind(&rec.key)
        .bind(&rec.action)
        .bind(&rec.before)
        .bind(&rec.after)
        .bind(&rec.source)
        .bind(&rec.actor)
        .bind(rec.at)
        .execute(&self.pool)
        .await
        .map_err(err)?;
        Ok(())
    }

    async fn list_audit(
        &self,
        app: Option<&str>,
        env: Option<&str>,
        limit: usize,
    ) -> StoreResult<Vec<AuditRec>> {
        let rows = sqlx::query(
            "SELECT * FROM config_audit
             WHERE ($1::text IS NULL OR app_id=$1) AND ($2::text IS NULL OR env=$2)
             ORDER BY id DESC LIMIT $3",
        )
        .bind(app)
        .bind(env)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(err)?;
        Ok(rows
            .iter()
            .map(|r| AuditRec {
                id: r.get("id"),
                app_id: r.get("app_id"),
                env: r.get("env"),
                key: r.get("key"),
                action: r.get("action"),
                before: r.get("before"),
                after: r.get("after"),
                source: r.get("source"),
                actor: r.get("actor"),
                at: r.get("at"),
            })
            .collect())
    }

    async fn upsert_instance(&self, i: InstanceState) -> StoreResult<()> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        common::pg::schema_read_guard(&mut tx).await.map_err(err)?;
        sqlx::query(
            "INSERT INTO config_instance(instance_id,app_id,env,revision,applied_ok,last_error,heartbeat_at,delivery)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8)
             ON CONFLICT (instance_id,app_id) DO UPDATE SET
               env=EXCLUDED.env, revision=EXCLUDED.revision, applied_ok=EXCLUDED.applied_ok,
               last_error=EXCLUDED.last_error, heartbeat_at=EXCLUDED.heartbeat_at, delivery=EXCLUDED.delivery",
        )
        .bind(&i.instance_id)
        .bind(&i.app_id)
        .bind(&i.env)
        .bind(&i.revision)
        .bind(i.applied_ok)
        .bind(&i.last_error)
        .bind(i.heartbeat_at)
        .bind(&i.delivery)
        .execute(&mut *tx)
        .await
        .map_err(err)?;
        if let Some(rev) = i.confirmed_revision() {
            sqlx::query("UPDATE config_release SET targets=jsonb_set(targets,ARRAY[$4::text],to_jsonb($5::bigint),false)
              WHERE app_id=$1 AND env=$2 AND revision=$3 AND active AND created_at <= $5
                AND targets -> $4::text = 'null'::jsonb")
                .bind(&i.app_id).bind(&i.env).bind(rev).bind(&i.instance_id).bind(i.heartbeat_at)
                .execute(&mut *tx).await.map_err(err)?;
        }
        tx.commit().await.map_err(err)?;
        Ok(())
    }

    async fn list_instances(
        &self,
        app: Option<&str>,
        env: Option<&str>,
    ) -> StoreResult<Vec<InstanceState>> {
        let rows = sqlx::query(
            "SELECT * FROM config_instance
             WHERE ($1::text IS NULL OR app_id=$1) AND ($2::text IS NULL OR env=$2)
             ORDER BY app_id, instance_id",
        )
        .bind(app)
        .bind(env)
        .fetch_all(&self.pool)
        .await
        .map_err(err)?;
        Ok(rows
            .iter()
            .map(|r| InstanceState {
                instance_id: r.get("instance_id"),
                app_id: r.get("app_id"),
                env: r.get("env"),
                revision: r.get("revision"),
                applied_ok: r.get("applied_ok"),
                last_error: r.get("last_error"),
                delivery: r.get("delivery"),
                heartbeat_at: r.get("heartbeat_at"),
            })
            .collect())
    }
}
