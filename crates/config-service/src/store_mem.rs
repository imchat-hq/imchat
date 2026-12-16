//! 内存存储（dev / 无 PG）：可选落盘单文件 data/config-center.json，重启存活。
//! 多副本部署必须用 PostgreSQL（本实现不做跨进程一致性）。

use crate::domain::{now_secs, AppDef, AuditRec, Entry, InstanceState, PublishReq, Release};
use crate::store::{ConfigStore, StoreError, StoreResult};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Clone, Default, Serialize, Deserialize)]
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
    // 只有文件不存在时才创建空状态，避免启动 seed 覆盖损坏或暂时不可读的文件。
    pub fn load(path: Option<PathBuf>) -> anyhow::Result<Self> {
        let state = if let Some(p) = &path {
            match std::fs::read(p) {
                Ok(bytes) => serde_json::from_slice(&bytes)?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => State::default(),
                Err(e) => return Err(e.into()),
            }
        } else {
            State::default()
        };
        Ok(Self {
            inner: Mutex::new(state),
            path,
        })
    }

    fn commit(&self, current: &mut State, next: State) -> StoreResult<()> {
        if let Some(path) = &self.path {
            let bytes = serde_json::to_vec_pretty(&next).map_err(anyhow::Error::from)?;
            common::fsutil::write_private(path, &bytes).map_err(anyhow::Error::from)?;
        }
        *current = next;
        Ok(())
    }

    fn next_id(s: &mut State) -> i64 {
        s.next_id += 1;
        s.next_id
    }
}

#[async_trait]
impl ConfigStore for MemStore {
    async fn seed_apps(&self, apps: Vec<AppDef>) -> StoreResult<()> {
        let mut current_state = lock(&self.inner);
        let mut s = current_state.clone();
        for a in apps {
            if !s.apps.iter().any(|x| x.app_id == a.app_id) {
                s.apps.push(a);
            }
        }
        self.commit(&mut current_state, s)?;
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
        let mut current_state = lock(&self.inner);
        let mut s = current_state.clone();
        match s
            .entries
            .iter_mut()
            .find(|e| e.app_id == entry.app_id && e.env == entry.env && e.key == entry.key)
        {
            Some(e) => *e = entry,
            None => s.entries.push(entry),
        }
        self.commit(&mut current_state, s)?;
        Ok(())
    }

    async fn delete_entry(&self, app: &str, env: &str, key: &str) -> StoreResult<bool> {
        let mut current_state = lock(&self.inner);
        let mut s = current_state.clone();
        let before = s.entries.len();
        s.entries
            .retain(|e| !(e.app_id == app && e.env == env && e.key == key));
        let removed = s.entries.len() < before;
        if removed {
            self.commit(&mut current_state, s)?;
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
        v.sort_by_key(|r| std::cmp::Reverse(r.revision));
        Ok(v)
    }

    async fn publish(&self, req: PublishReq) -> StoreResult<Release> {
        let mut current_state = lock(&self.inner);
        let mut s = current_state.clone();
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
        let now = now_secs();
        let targets = s
            .instances
            .iter()
            .filter(|i| i.app_id == req.app_id && i.env == req.env && i.heartbeat_at >= now - 60)
            .map(|i| (i.instance_id.clone(), None))
            .collect();
        let rel = Release {
            targets: Some(targets),
            id: Self::next_id(&mut s),
            app_id: req.app_id,
            env: req.env,
            revision: cur_rev + 1,
            snapshot: req.snapshot,
            source: req.source,
            commit_sha: req.commit_sha,
            note: req.note,
            created_by: req.actor,
            created_at: now,
            active: true,
        };
        s.releases.push(rel.clone());
        self.commit(&mut current_state, s)?;
        Ok(rel)
    }

    async fn append_audit(&self, mut rec: AuditRec) -> StoreResult<()> {
        let mut current_state = lock(&self.inner);
        let mut s = current_state.clone();
        rec.id = Self::next_id(&mut s);
        s.audit.push(rec);
        self.commit(&mut current_state, s)?;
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
        v.sort_by_key(|a| std::cmp::Reverse(a.id));
        v.truncate(limit);
        Ok(v)
    }

    async fn upsert_instance(&self, inst: InstanceState) -> StoreResult<()> {
        let mut current_state = lock(&self.inner);
        let mut s = current_state.clone();
        if let Some(rev) = inst.confirmed_revision() {
            if let Some(stamp) = s
                .releases
                .iter_mut()
                .find(|r| {
                    r.active
                        && r.app_id == inst.app_id
                        && r.env == inst.env
                        && r.revision == rev
                        && inst.heartbeat_at >= r.created_at
                })
                .and_then(|r| r.targets.as_mut())
                .and_then(|m| m.get_mut(&inst.instance_id))
            {
                stamp.get_or_insert(inst.heartbeat_at);
            }
        }
        match s
            .instances
            .iter_mut()
            .find(|i| i.instance_id == inst.instance_id && i.app_id == inst.app_id)
        {
            Some(i) => *i = inst,
            None => s.instances.push(inst),
        }
        self.commit(&mut current_state, s)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn damaged_file_is_not_replaced_by_empty_state() {
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::write(&path, b"{").unwrap();
        assert!(MemStore::load(Some(path.clone())).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{");
        std::fs::remove_file(path).unwrap();
    }
    #[tokio::test]
    async fn failed_publish_keeps_previous_release_and_allows_retry() {
        let dir = std::env::temp_dir().join(format!("eim-publish-{}", uuid::Uuid::new_v4()));
        let path = dir.join("state.json");
        let mut store = MemStore::load(Some(path.clone())).unwrap();
        let mut req = PublishReq {
            app_id: "auth".into(),
            env: "test".into(),
            snapshot: Default::default(),
            source: "test".into(),
            commit_sha: None,
            note: String::new(),
            actor: "test".into(),
            base_revision: Some(0),
        };
        store.publish(req.clone()).await.unwrap();
        req.base_revision = Some(1);
        store.path = Some(dir.join("state.json/invalid"));
        assert!(store.publish(req.clone()).await.is_err());
        assert_eq!(
            store
                .active_release("auth", "test")
                .await
                .unwrap()
                .unwrap()
                .revision,
            1
        );
        assert_eq!(
            MemStore::load(Some(path.clone()))
                .unwrap()
                .list_releases("auth", "test")
                .await
                .unwrap()
                .len(),
            1
        );
        store.path = Some(path);
        assert_eq!(store.publish(req).await.unwrap().revision, 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
