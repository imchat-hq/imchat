//! 通讯录分组存储抽象与内存实现。
//!
//! 内存实现使用进程内 `Mutex` 串行化全部写操作（等价于 PG advisory lock），
//! 成员校验借助共享用户目录（`UserStore`），仅用于开发/演示。

use super::model::{
    clean_name, dedup_ids, ContactGroup, ContactGroupError, ContactGroupView,
    CreateContactGroupRequest, UpdateContactGroupRequest, MAX_GROUPS_PER_USER,
    MAX_MEMBERS_PER_GROUP,
};
use crate::auth::store::UserStore;
use async_trait::async_trait;
use protocol::api::UserStatus;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[async_trait]
pub trait ContactGroupStore: Send + Sync {
    /// 当前用户的全部分组（含成员数），按 sort_order、name 排序。
    async fn list(&self, owner: Uuid) -> Result<Vec<ContactGroupView>, ContactGroupError>;

    async fn create(
        &self,
        owner: Uuid,
        req: &CreateContactGroupRequest,
    ) -> Result<ContactGroup, ContactGroupError>;

    async fn update(
        &self,
        owner: Uuid,
        id: Uuid,
        req: &UpdateContactGroupRequest,
    ) -> Result<ContactGroup, ContactGroupError>;

    async fn delete(&self, owner: Uuid, id: Uuid) -> Result<(), ContactGroupError>;

    /// 分组内联系人 id 列表（owner 隔离；非本人视为不存在）。
    async fn members(&self, owner: Uuid, id: Uuid) -> Result<Vec<Uuid>, ContactGroupError>;

    /// 全量替换分组成员。
    async fn set_members(
        &self,
        owner: Uuid,
        id: Uuid,
        user_ids: &[Uuid],
    ) -> Result<(), ContactGroupError>;
}

// ==================== 内存实现 ====================

#[derive(Default)]
struct MemoryInner {
    groups: HashMap<Uuid, ContactGroup>,
    /// group_id → contact_user_id 集合
    members: HashMap<Uuid, BTreeSet<Uuid>>,
}

pub struct MemoryContactGroupStore {
    inner: Mutex<MemoryInner>,
    user_store: Arc<dyn UserStore>,
}

impl MemoryContactGroupStore {
    pub fn new(user_store: Arc<dyn UserStore>) -> Self {
        Self {
            inner: Mutex::new(MemoryInner::default()),
            user_store,
        }
    }

    /// 校验成员均为存在且 active 的用户（保持首次出现顺序、去重后返回）。
    async fn validate_members(&self, user_ids: &[Uuid]) -> Result<Vec<Uuid>, ContactGroupError> {
        let ids = dedup_ids(user_ids);
        if ids.len() > MAX_MEMBERS_PER_GROUP {
            return Err(ContactGroupError::TooManyMembers);
        }
        for id in &ids {
            let user = self
                .user_store
                .get_by_id(*id)
                .await
                .map_err(|e| ContactGroupError::Backend(e.to_string()))?
                .ok_or(ContactGroupError::InvalidMember)?;
            if user.status != UserStatus::Active {
                return Err(ContactGroupError::InvalidMember);
            }
        }
        Ok(ids)
    }

    fn ensure_owner(
        inner: &MemoryInner,
        owner: Uuid,
        id: Uuid,
    ) -> Result<ContactGroup, ContactGroupError> {
        inner
            .groups
            .get(&id)
            .filter(|g| g.user_id == owner)
            .cloned()
            .ok_or(ContactGroupError::NotFound)
    }
}

#[async_trait]
impl ContactGroupStore for MemoryContactGroupStore {
    async fn list(&self, owner: Uuid) -> Result<Vec<ContactGroupView>, ContactGroupError> {
        let inner = self.inner.lock().unwrap();
        let mut views: Vec<ContactGroupView> = inner
            .groups
            .values()
            .filter(|g| g.user_id == owner)
            .map(|g| ContactGroupView {
                id: g.id,
                name: g.name.clone(),
                sort_order: g.sort_order,
                member_count: inner
                    .members
                    .get(&g.id)
                    .map(|set| set.len() as i64)
                    .unwrap_or(0),
            })
            .collect();
        views.sort_by(|a, b| {
            a.sort_order
                .cmp(&b.sort_order)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(views)
    }

    async fn create(
        &self,
        owner: Uuid,
        req: &CreateContactGroupRequest,
    ) -> Result<ContactGroup, ContactGroupError> {
        let name = clean_name(&req.name)?;
        let mut inner = self.inner.lock().unwrap();
        let count = inner.groups.values().filter(|g| g.user_id == owner).count();
        if count >= MAX_GROUPS_PER_USER {
            return Err(ContactGroupError::TooManyGroups);
        }
        let key = name.to_lowercase();
        if inner
            .groups
            .values()
            .any(|g| g.user_id == owner && g.name.to_lowercase() == key)
        {
            return Err(ContactGroupError::NameTaken);
        }

        let id = Uuid::new_v4();
        let now = now_ms();
        let group = ContactGroup {
            id,
            user_id: owner,
            name,
            sort_order: 0,
            created_at: now,
            updated_at: now,
        };
        inner.groups.insert(id, group.clone());
        Ok(group)
    }

    async fn update(
        &self,
        owner: Uuid,
        id: Uuid,
        req: &UpdateContactGroupRequest,
    ) -> Result<ContactGroup, ContactGroupError> {
        let mut inner = self.inner.lock().unwrap();
        let existing = Self::ensure_owner(&inner, owner, id)?;

        let mut new = existing.clone();
        if let Some(raw) = &req.name {
            let name = clean_name(raw)?;
            let key = name.to_lowercase();
            if inner
                .groups
                .values()
                .any(|g| g.user_id == owner && g.id != id && g.name.to_lowercase() == key)
            {
                return Err(ContactGroupError::NameTaken);
            }
            new.name = name;
        }
        if let Some(sort_order) = req.sort_order {
            new.sort_order = sort_order;
        }
        new.updated_at = now_ms();
        inner.groups.insert(id, new.clone());
        Ok(new)
    }

    async fn delete(&self, owner: Uuid, id: Uuid) -> Result<(), ContactGroupError> {
        let mut inner = self.inner.lock().unwrap();
        Self::ensure_owner(&inner, owner, id)?;
        inner.groups.remove(&id);
        inner.members.remove(&id);
        Ok(())
    }

    async fn members(&self, owner: Uuid, id: Uuid) -> Result<Vec<Uuid>, ContactGroupError> {
        let inner = self.inner.lock().unwrap();
        Self::ensure_owner(&inner, owner, id)?;
        Ok(inner
            .members
            .get(&id)
            .map(|set| set.iter().copied().collect())
            .unwrap_or_default())
    }

    async fn set_members(
        &self,
        owner: Uuid,
        id: Uuid,
        user_ids: &[Uuid],
    ) -> Result<(), ContactGroupError> {
        // 先校验 owner（非本人 404，不泄露分组存在性），再校验成员。
        {
            let inner = self.inner.lock().unwrap();
            Self::ensure_owner(&inner, owner, id)?;
        }
        let ids = self.validate_members(user_ids).await?;
        let mut inner = self.inner.lock().unwrap();
        Self::ensure_owner(&inner, owner, id)?;
        if ids.is_empty() {
            inner.members.remove(&id);
        } else {
            inner.members.insert(id, ids.into_iter().collect());
        }
        Ok(())
    }
}
