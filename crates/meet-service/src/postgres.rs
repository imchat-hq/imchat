//! PostgreSQL 版会议存储（生产；集群多副本安全）
//!
//! 表：
//! - `eim_meetings`：会议主表
//! - `eim_meeting_participants`：参会人快照
//!
//! 启动时幂等建表（CREATE TABLE IF NOT EXISTS）；时间戳统一 unix 毫秒（BIGINT）。

use crate::model::{
    LocationType, Meeting, MeetingPatch, MeetingPerson, MeetingStatus, ParticipantStatus,
    WebhookEventRecord,
};
use crate::store::{MeetingStore, StoreError, StoreResult};
use async_trait::async_trait;
use sqlx::postgres::PgPool;
use sqlx::Row;
use std::collections::HashMap;
use uuid::Uuid;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS eim_meetings (
    id UUID PRIMARY KEY,
    meeting_no TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    agenda TEXT NOT NULL DEFAULT '',
    start_at BIGINT NOT NULL,
    end_at BIGINT NOT NULL,
    location_type TEXT NOT NULL DEFAULT 'online',
    location TEXT NOT NULL DEFAULT '',
    organizer_user_id TEXT NOT NULL,
    organizer_name TEXT NOT NULL DEFAULT '',
    organizer_avatar TEXT,
    organizer_color TEXT,
    status TEXT NOT NULL DEFAULT 'scheduled',
    room_name TEXT,
    started_at BIGINT,
    ended_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_meetings_organizer ON eim_meetings (organizer_user_id, start_at);
ALTER TABLE eim_meetings ADD COLUMN IF NOT EXISTS cleanup_since BIGINT;
CREATE INDEX IF NOT EXISTS idx_pending_rooms ON eim_meetings(cleanup_since) WHERE cleanup_since IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_meetings_room ON eim_meetings (room_name);
-- 列表分页 / 时间冲突检测按 start_at 范围查询
CREATE INDEX IF NOT EXISTS idx_meetings_start ON eim_meetings (start_at);
CREATE TABLE IF NOT EXISTS eim_meeting_participants (
    meeting_id UUID NOT NULL,
    user_id TEXT NOT NULL,
    name TEXT NOT NULL DEFAULT '',
    avatar TEXT,
    color TEXT,
    status TEXT NOT NULL DEFAULT 'accepted',
    PRIMARY KEY (meeting_id, user_id)
);
CREATE INDEX IF NOT EXISTS idx_meeting_participants_user ON eim_meeting_participants (user_id);
ALTER TABLE eim_meeting_participants ADD COLUMN IF NOT EXISTS status TEXT NOT NULL DEFAULT 'accepted';
"#;

/// 迁移 v2：Webhook 事件落库（幂等键持久化 + 审计）
const MIGRATION_V2_WEBHOOK_EVENTS: &str = r#"
CREATE TABLE IF NOT EXISTS eim_meeting_webhook_events (
    id BIGSERIAL PRIMARY KEY,
    event_id TEXT,
    dedup_key TEXT UNIQUE,
    event TEXT NOT NULL,
    room_name TEXT NOT NULL DEFAULT '',
    meeting_id UUID,
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    received_at BIGINT NOT NULL,
    outcome TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_meeting_webhook_events_meeting
    ON eim_meeting_webhook_events (meeting_id, received_at);
CREATE INDEX IF NOT EXISTS idx_meeting_webhook_events_room
    ON eim_meeting_webhook_events (room_name, received_at);
"#;

const COLS: &str = "id, meeting_no, title, agenda, start_at, end_at, location_type, location, \
                    organizer_user_id, organizer_name, organizer_avatar, organizer_color, \
                    status, room_name, cleanup_since, started_at, ended_at, created_at, updated_at";

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn map_row(row: &sqlx::postgres::PgRow) -> Result<Meeting, sqlx::Error> {
    Ok(Meeting {
        id: row.try_get("id")?,
        meeting_no: row.try_get("meeting_no")?,
        title: row.try_get("title")?,
        agenda: row.try_get("agenda")?,
        start_at: row.try_get("start_at")?,
        end_at: row.try_get("end_at")?,
        location_type: LocationType::parse(&row.try_get::<String, _>("location_type")?)
            .unwrap_or_default(),
        location: row.try_get("location")?,
        organizer: MeetingPerson {
            user_id: row.try_get("organizer_user_id")?,
            name: row.try_get("organizer_name")?,
            avatar: row.try_get("organizer_avatar")?,
            color: row.try_get("organizer_color")?,
            status: ParticipantStatus::Accepted,
        },
        participants: Vec::new(), // 由 load_participants 填充
        status: MeetingStatus::parse(&row.try_get::<String, _>("status")?).unwrap_or_default(),
        cleanup_since: row.try_get("cleanup_since")?,
        room_name: row.try_get("room_name")?,
        started_at: row.try_get("started_at")?,
        ended_at: row.try_get("ended_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn map_person(row: &sqlx::postgres::PgRow) -> Result<MeetingPerson, sqlx::Error> {
    Ok(MeetingPerson {
        user_id: row.try_get("user_id")?,
        name: row.try_get("name")?,
        avatar: row.try_get("avatar")?,
        color: row.try_get("color")?,
        status: ParticipantStatus::parse(&row.try_get::<String, _>("status")?)
            .unwrap_or(ParticipantStatus::Accepted),
    })
}

pub struct PgStore {
    pool: PgPool,
}

impl PgStore {
    pub async fn connect(url: &str, max_connections: u32) -> anyhow::Result<Self> {
        let pool = common::pg::pg_pool(url, max_connections).await?;
        common::pg::apply_migrations(
            &pool,
            "meet-service",
            &[
                common::pg::Migration {
                    version: 1,
                    name: "baseline",
                    sql: SCHEMA,
                },
                common::pg::Migration {
                    version: 2,
                    name: "webhook_events",
                    sql: MIGRATION_V2_WEBHOOK_EVENTS,
                },
            ],
        )
        .await?;
        Ok(Self { pool })
    }

    fn db_err(e: sqlx::Error) -> StoreError {
        StoreError::Db(e.to_string())
    }

    /// 为会议列表批量填充参会人（避免 N+1）
    async fn load_participants(&self, meetings: &mut [Meeting]) -> StoreResult<()> {
        if meetings.is_empty() {
            return Ok(());
        }
        let ids: Vec<Uuid> = meetings.iter().map(|m| m.id).collect();
        let rows = sqlx::query(
            "SELECT meeting_id, user_id, name, avatar, color, status \
             FROM eim_meeting_participants WHERE meeting_id = ANY($1)",
        )
        .bind(&ids)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::db_err)?;

        let mut grouped: HashMap<Uuid, Vec<MeetingPerson>> = HashMap::new();
        for row in &rows {
            let meeting_id: Uuid = row.try_get("meeting_id").map_err(Self::db_err)?;
            grouped
                .entry(meeting_id)
                .or_default()
                .push(map_person(row).map_err(Self::db_err)?);
        }
        for m in meetings.iter_mut() {
            m.participants = grouped.remove(&m.id).unwrap_or_default();
        }
        Ok(())
    }

    async fn get_by_room(&self, room_name: &str) -> StoreResult<Option<Meeting>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM eim_meetings WHERE room_name = $1"
        )))
        .bind(room_name)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::db_err)?;
        let Some(row) = row else { return Ok(None) };
        let mut meeting = map_row(&row).map_err(Self::db_err)?;
        self.load_participants(std::slice::from_mut(&mut meeting))
            .await?;
        Ok(Some(meeting))
    }
}

#[async_trait]
impl MeetingStore for PgStore {
    async fn create(&self, meeting: Meeting) -> StoreResult<Meeting> {
        let mut tx = self.pool.begin().await.map_err(Self::db_err)?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO eim_meetings ({COLS}) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,NULL,$15,$16,$17,$18)"
        )))
        .bind(meeting.id)
        .bind(&meeting.meeting_no)
        .bind(&meeting.title)
        .bind(&meeting.agenda)
        .bind(meeting.start_at)
        .bind(meeting.end_at)
        .bind(meeting.location_type.as_str())
        .bind(&meeting.location)
        .bind(&meeting.organizer.user_id)
        .bind(&meeting.organizer.name)
        .bind(&meeting.organizer.avatar)
        .bind(&meeting.organizer.color)
        .bind(meeting.status.as_str())
        .bind(&meeting.room_name)
        .bind(meeting.started_at)
        .bind(meeting.ended_at)
        .bind(meeting.created_at)
        .bind(meeting.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(Self::db_err)?;

        for p in &meeting.participants {
            sqlx::query(
                "INSERT INTO eim_meeting_participants \
                 (meeting_id, user_id, name, avatar, color, status) \
                 VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING",
            )
            .bind(meeting.id)
            .bind(&p.user_id)
            .bind(&p.name)
            .bind(&p.avatar)
            .bind(&p.color)
            .bind(p.status.as_str())
            .execute(&mut *tx)
            .await
            .map_err(Self::db_err)?;
        }
        tx.commit().await.map_err(Self::db_err)?;
        Ok(meeting)
    }

    async fn get(&self, id: Uuid) -> StoreResult<Option<Meeting>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM eim_meetings WHERE id = $1"
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::db_err)?;
        let Some(row) = row else { return Ok(None) };
        let mut meeting = map_row(&row).map_err(Self::db_err)?;
        self.load_participants(std::slice::from_mut(&mut meeting))
            .await?;
        Ok(Some(meeting))
    }

    async fn list(
        &self,
        user_id: &str,
        from: Option<i64>,
        to: Option<i64>,
    ) -> StoreResult<Vec<Meeting>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM eim_meetings m \
             WHERE (m.organizer_user_id = $1 OR EXISTS ( \
                 SELECT 1 FROM eim_meeting_participants p \
                 WHERE p.meeting_id = m.id AND p.user_id = $1)) \
               AND ($2::BIGINT IS NULL OR m.start_at >= $2) \
               AND ($3::BIGINT IS NULL OR m.start_at <= $3) \
             ORDER BY m.start_at ASC, m.created_at ASC"
        )))
        .bind(user_id)
        .bind(from)
        .bind(to)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::db_err)?;

        let mut out: Vec<Meeting> = rows
            .iter()
            .map(map_row)
            .collect::<Result<_, _>>()
            .map_err(Self::db_err)?;
        self.load_participants(&mut out).await?;
        Ok(out)
    }

    async fn update(&self, id: Uuid, patch: &MeetingPatch) -> StoreResult<Meeting> {
        let affected = sqlx::query(
            "UPDATE eim_meetings SET \
               title = COALESCE($2, title), \
               agenda = COALESCE($3, agenda), \
               start_at = COALESCE($4, start_at), \
               end_at = COALESCE($5, end_at), \
               updated_at = $6 \
             WHERE id = $1",
        )
        .bind(id)
        .bind(&patch.title)
        .bind(&patch.agenda)
        .bind(patch.start_at)
        .bind(patch.end_at)
        .bind(now_ms())
        .execute(&self.pool)
        .await
        .map_err(Self::db_err)?
        .rows_affected();
        if affected == 0 {
            return Err(StoreError::NotFound);
        }
        self.get(id).await?.ok_or(StoreError::NotFound)
    }

    async fn pending_rooms(&self) -> StoreResult<Vec<(Uuid, String, i64)>> {
        sqlx::query_as("SELECT id,room_name,cleanup_since FROM eim_meetings WHERE cleanup_since IS NOT NULL AND status='cancelled'").fetch_all(&self.pool).await.map_err(Self::db_err)
    }
    async fn room_deleted(&self, id: Uuid) -> StoreResult<()> {
        sqlx::query(
            "UPDATE eim_meetings SET cleanup_since=NULL WHERE id=$1 AND cleanup_since IS NOT NULL",
        )
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(Self::db_err)?;
        Ok(())
    }
    async fn cancel(&self, id: Uuid) -> StoreResult<Meeting> {
        let affected = sqlx::query(
            "UPDATE eim_meetings SET cleanup_since=CASE WHEN status='cancelled' THEN cleanup_since WHEN room_name IS NOT NULL THEN $2 END, status = 'cancelled', updated_at = $2 WHERE id = $1",
        )
        .bind(id)
        .bind(now_ms())
        .execute(&self.pool)
        .await
        .map_err(Self::db_err)?
        .rows_affected();
        if affected == 0 {
            return Err(StoreError::NotFound);
        }
        self.get(id).await?.ok_or(StoreError::NotFound)
    }

    async fn add_participants(&self, id: Uuid, people: Vec<MeetingPerson>) -> StoreResult<Meeting> {
        let mut tx = self.pool.begin().await.map_err(Self::db_err)?;
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM eim_meetings WHERE id = $1)")
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(Self::db_err)?;
        if !exists {
            return Err(StoreError::NotFound);
        }

        for p in &people {
            sqlx::query(
                "INSERT INTO eim_meeting_participants \
                 (meeting_id, user_id, name, avatar, color, status) \
                 VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(&p.user_id)
            .bind(&p.name)
            .bind(&p.avatar)
            .bind(&p.color)
            .bind(p.status.as_str())
            .execute(&mut *tx)
            .await
            .map_err(Self::db_err)?;
        }
        sqlx::query("UPDATE eim_meetings SET updated_at = $2 WHERE id = $1")
            .bind(id)
            .bind(now_ms())
            .execute(&mut *tx)
            .await
            .map_err(Self::db_err)?;
        tx.commit().await.map_err(Self::db_err)?;
        self.get(id).await?.ok_or(StoreError::NotFound)
    }

    async fn set_participant_status(
        &self,
        id: Uuid,
        user_id: &str,
        status: ParticipantStatus,
    ) -> StoreResult<Meeting> {
        let affected = sqlx::query(
            "UPDATE eim_meeting_participants SET status = $3 \
             WHERE meeting_id = $1 AND user_id = $2",
        )
        .bind(id)
        .bind(user_id)
        .bind(status.as_str())
        .execute(&self.pool)
        .await
        .map_err(Self::db_err)?
        .rows_affected();
        if affected == 0 {
            return Err(StoreError::NotFound);
        }
        sqlx::query("UPDATE eim_meetings SET updated_at = $2 WHERE id = $1")
            .bind(id)
            .bind(now_ms())
            .execute(&self.pool)
            .await
            .map_err(Self::db_err)?;
        self.get(id).await?.ok_or(StoreError::NotFound)
    }

    async fn mark_started(&self, room_name: &str, at: i64) -> StoreResult<Option<Meeting>> {
        sqlx::query(
            "UPDATE eim_meetings \
             SET started_at = COALESCE(started_at, $2), \
                 updated_at = CASE WHEN started_at IS NULL THEN $2 ELSE updated_at END \
             WHERE room_name = $1",
        )
        .bind(room_name)
        .bind(at)
        .execute(&self.pool)
        .await
        .map_err(Self::db_err)?;
        self.get_by_room(room_name).await
    }

    async fn mark_ended(&self, room_name: &str, at: i64) -> StoreResult<Option<Meeting>> {
        sqlx::query(
            "UPDATE eim_meetings \
             SET ended_at = COALESCE(ended_at, $2), status = 'ended', \
                 updated_at = CASE WHEN ended_at IS NULL THEN $2 ELSE updated_at END \
             WHERE room_name = $1 AND status <> 'cancelled'",
        )
        .bind(room_name)
        .bind(at)
        .execute(&self.pool)
        .await
        .map_err(Self::db_err)?;
        self.get_by_room(room_name).await
    }

    async fn webhook_event_exists(&self, dedup_key: &str) -> StoreResult<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM eim_meeting_webhook_events WHERE dedup_key = $1)",
        )
        .bind(dedup_key)
        .fetch_one(&self.pool)
        .await
        .map_err(Self::db_err)
    }

    async fn record_webhook_event(&self, record: &WebhookEventRecord) -> StoreResult<()> {
        sqlx::query(
            "INSERT INTO eim_meeting_webhook_events \
             (event_id, dedup_key, event, room_name, meeting_id, payload, received_at, outcome) \
             VALUES ($1, $2, $3, $4, $5, $6::jsonb, $7, $8) \
             ON CONFLICT (dedup_key) DO NOTHING",
        )
        .bind(&record.event_id)
        .bind(&record.dedup_key)
        .bind(&record.event)
        .bind(&record.room_name)
        .bind(record.meeting_id)
        .bind(record.payload.to_string())
        .bind(record.received_at)
        .bind(&record.outcome)
        .execute(&self.pool)
        .await
        .map_err(Self::db_err)?;
        Ok(())
    }

    async fn list_webhook_events(&self, meeting_id: Uuid) -> StoreResult<Vec<WebhookEventRecord>> {
        let rows = sqlx::query(
            "SELECT event_id, dedup_key, event, room_name, meeting_id, payload::text AS payload, \
                    received_at, outcome \
             FROM eim_meeting_webhook_events \
             WHERE meeting_id = $1 ORDER BY received_at ASC, id ASC",
        )
        .bind(meeting_id)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::db_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let payload_text: String = row.try_get("payload").map_err(Self::db_err)?;
            out.push(WebhookEventRecord {
                event_id: row.try_get("event_id").map_err(Self::db_err)?,
                dedup_key: row.try_get("dedup_key").map_err(Self::db_err)?,
                event: row.try_get("event").map_err(Self::db_err)?,
                room_name: row.try_get("room_name").map_err(Self::db_err)?,
                meeting_id: row.try_get("meeting_id").map_err(Self::db_err)?,
                payload: serde_json::from_str(&payload_text).unwrap_or(serde_json::Value::Null),
                received_at: row.try_get("received_at").map_err(Self::db_err)?,
                outcome: row.try_get("outcome").map_err(Self::db_err)?,
            });
        }
        Ok(out)
    }
}
