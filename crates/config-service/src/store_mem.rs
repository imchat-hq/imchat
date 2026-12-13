//! 内存存储（dev / 无 PG）：可选落盘单文件 data/config-center.json，重启存活。
//! 多副本部署必须用 PostgreSQL（本实现不做跨进程一致性）。

use crate::domain::{now_secs, AppDef, AuditRec, Entry, InstanceState, PublishReq, Release};
use crate::store::{ConfigStore, StoreError, StoreResult};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Default, Serialize, Deserialize)]
struct State {
    apps: Vec<AppDef>,
    entries: Vec<Entry>,
    releases: Vec<Release>,
    audit: Vec<AuditRec>,
    instances: Vec<InstanceState>,
    next_id: i64,
}

pub struct MemStore {
    inner: Mutex<State>,
    path: Option<PathBuf>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl MemStore {
    pub fn load(path: Option<PathBuf>) -> Self {
        let state = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str::<State>(&t).ok())
            .unwrap_or_default();
        Self {
            inner: Mutex::new(state),
            path,
        }
    }

    fn persist(&self, s: &State) {
        if let Some(p) = &self.path {
            if let Ok(text) = serde_json::to_string_pretty(s) {
                if let Err(e) = common::fsutil::write_private(p, text.as_bytes()) {
                    tracing::warn!(path = %p.display(), "配置中心内存存储落盘失败: {e}");
                }
            }
        }
    }

    fn next_id(s: &mut State) -> i64 {
        s.next_id += 1;
        s.next_id
    }
}

#[async_trait]
impl ConfigStore for MemStore {
    async fn seed_apps(&self, apps: Vec<AppDef>) -> StoreResult<()> {
        let mut s = lock(&self.inner);
        for a in apps {
            if !s.apps.iter().any(|x| x.app_id == a.app_id) {
                s.apps.push(a);
            }
        }
        self.persist(&s);
        Ok(())
    }

    async fn list_apps(&self) -> StoreResult<Vec<AppDef>> {
        Ok(lock(&self.inner).apps.clone())
    }

    async fn list_entries(&self, app: &str, env: &str) -> StoreResult<Vec<Entry>> {
        let s = lock(&self.inner);
        let mut v: Vec<Entry> = s
            .entries
            .iter()
            .filter(|e| e.app_id == app && e.env == env)
            .cloned()
            .collect();
        v.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(v)
    }

    async fn upsert_entry(&self, entry: Entry) -> StoreResult<()> {
        let mut s = lock(&self.inner);
        match s
            .entries
            .iter_mut()
            .find(|e| e.app_id == entry.app_id && e.env == entry.env && e.key == entry.key)
        {
            Some(e) => *e = entry,
            None => s.entries.push(entry),
        }
        self.persist(&s);
        Ok(())
    }

    async fn delete_entry(&self, app: &str, env: &str, key: &str) -> StoreResult<bool> {
        let mut s = lock(&self.inner);
        let before = s.entries.len();
        s.entries
            .retain(|e| !(e.app_id == app && e.env == env && e.key == key));
        let removed = s.entries.len() < before;
        if removed {
            self.persist(&s);
        }
        Ok(removed)
    }

    async fn active_release(&self, app: &str, env: &str) -> StoreResult<Option<Release>> {
        Ok(lock(&self.inner)
            .releases
            .iter()
            .find(|r| r.app_id == app && r.env == env && r.active)
            .cloned())
    }

    async fn get_release(
        &self,
        app: &str,
        env: &str,
        revision: i64,
    ) -> StoreResult<Option<Release>> {
        Ok(lock(&self.inner)
            .releases
            .iter()
            .find(|r| r.app_id == app && r.env == env && r.revision == revision)
            .cloned())
    }

    async fn list_releases(&self, app: &str, env: &str) -> StoreResult<Vec<Release>> {
        let s = lock(&self.inner);
        let mut v: Vec<Release> = s
            .releases
            .iter()
            .filter(|r| r.app_id == app && r.env == env)
            .cloned()
            .collect();
        v.sort_by(|a, b| b.revision.cmp(&a.revision));
        Ok(v)
    }

    async fn publish(&self, req: PublishReq) -> StoreResult<Release> {
        let mut s = lock(&self.inner);
        let current = s
            .releases
            .iter()
            .find(|r| r.app_id == req.app_id && r.env == req.env && r.active);
        let cur_rev = current.map(|r| r.revision).unwrap_or(0);
        if let Some(base) = req.base_revision {
            if base != cur_rev {
                return Err(StoreError::Conflict);
            }
        }
        for r in s
            .releases
            .iter_mut()
            .filter(|r| r.app_id == req.app_id && r.env == req.env && r.active)
        {
            r.active = false;
        }
        let rel = Release {
            id: Self::next_id(&mut s),
            app_id: req.app_id,
            env: req.env,
            revision: cur_rev + 1,
            snapshot: req.snapshot,
            source: req.source,
            commit_sha: req.commit_sha,
            note: req.note,
            created_by: req.actor,
            created_at: now_secs(),
            active: true,
        };
        s.releases.push(rel.clone());
        self.persist(&s);
        Ok(rel)
    }

    async fn append_audit(&self, mut rec: AuditRec) -> StoreResult<()> {
        let mut s = lock(&self.inner);
        rec.id = Self::next_id(&mut s);
        s.audit.push(rec);
        self.persist(&s);
        Ok(())
    }

    async fn list_audit(
        &self,
        app: Option<&str>,
        env: Option<&str>,
        limit: usize,
    ) -> StoreResult<Vec<AuditRec>> {
        let s = lock(&self.inner);
        let mut v: Vec<AuditRec> = s
            .audit
            .iter()
            .filter(|a| app.is_none_or(|x| a.app_id == x) && env.is_none_or(|x| a.env == x))
            .cloned()
            .collect();
        v.sort_by(|a, b| b.id.cmp(&a.id));
        v.truncate(limit);
        Ok(v)
    }

    async fn upsert_instance(&self, inst: InstanceState) -> StoreResult<()> {
        let mut s = lock(&self.inner);
        match s
            .instances
            .iter_mut()
            .find(|i| i.instance_id == inst.instance_id && i.app_id == inst.app_id)
        {
            Some(i) => *i = inst,
            None => s.instances.push(inst),
        }
        self.persist(&s);
        Ok(())
    }

    async fn list_instances(
        &self,
        app: Option<&str>,
        env: Option<&str>,
    ) -> StoreResult<Vec<InstanceState>> {
        let s = lock(&self.inner);
        let mut v: Vec<InstanceState> = s
            .instances
            .iter()
            .filter(|i| app.is_none_or(|x| i.app_id == x) && env.is_none_or(|x| i.env == x))
            .cloned()
            .collect();
        v.sort_by(|a, b| (&a.app_id, &a.instance_id).cmp(&(&b.app_id, &b.instance_id)));
        Ok(v)
    }
}
