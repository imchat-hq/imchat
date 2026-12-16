//! 部门存储抽象与内存实现。
//!
//! 内存实现使用进程内 `Mutex` 串行化全部写操作（等价于 PG advisory lock），
//! 仅用于开发/演示：重启后恢复种子状态。

use super::model::{
    clean_name, AuditEntry, CreateDepartmentRequest, Department, DepartmentDetail, DepartmentError,
    DepartmentNode, MergeDepartmentRequest, MoveDepartmentRequest, SetUserDepartmentsRequest,
    UpdateDepartmentRequest, UserDepartmentAssignment, UserDepartmentInfo, BACKFILL_MIGRATION,
    MAX_DEPTH,
};
use super::tree::{build_forest, member_counts, TreeIndex};
use crate::auth::store::{ProfilePatch, StoredUser, UserStore};
use async_trait::async_trait;
use protocol::api::UserStatus;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[async_trait]
pub trait DepartmentStore: Send + Sync {
    async fn tree(&self) -> Result<Vec<DepartmentNode>, DepartmentError>;

    async fn list_flat(&self) -> Result<Vec<Department>, DepartmentError>;

    async fn get(&self, id: Uuid) -> Result<Option<Department>, DepartmentError>;

    async fn get_detail(&self, id: Uuid) -> Result<Option<DepartmentDetail>, DepartmentError>;

    /// 返回（分页后的 user_id 列表，去重总数）。
    async fn members(
        &self,
        id: Uuid,
        recursive: bool,
        limit: usize,
        offset: usize,
    ) -> Result<(Vec<Uuid>, usize), DepartmentError>;

    async fn audit(&self, limit: usize, offset: usize) -> Result<Vec<AuditEntry>, DepartmentError>;

    /// user_id → 主部门 id 与完整名称路径（批量，供 `/api/v1/users` 使用）。
    async fn user_department_map(
        &self,
    ) -> Result<HashMap<Uuid, UserDepartmentInfo>, DepartmentError>;

    async fn create(
        &self,
        actor: Option<Uuid>,
        req: &CreateDepartmentRequest,
    ) -> Result<Department, DepartmentError>;

    async fn update(
        &self,
        actor: Option<Uuid>,
        id: Uuid,
        req: &UpdateDepartmentRequest,
    ) -> Result<Department, DepartmentError>;

    async fn delete(&self, actor: Option<Uuid>, id: Uuid) -> Result<(), DepartmentError>;

    async fn move_department(
        &self,
        actor: Option<Uuid>,
        id: Uuid,
        req: &MoveDepartmentRequest,
    ) -> Result<Department, DepartmentError>;

    async fn merge(
        &self,
        actor: Option<Uuid>,
        id: Uuid,
        req: &MergeDepartmentRequest,
    ) -> Result<(), DepartmentError>;

    async fn set_user_departments(
        &self,
        actor: Option<Uuid>,
        user_id: Uuid,
        req: &SetUserDepartmentsRequest,
    ) -> Result<UserDepartmentAssignment, DepartmentError>;

    /// 存量文本回填（迁移标记保证只执行一次）；返回是否实际执行。
    async fn backfill(&self, users: &[StoredUser]) -> Result<bool, DepartmentError>;
}

// ==================== 内存实现 ====================

#[derive(Default)]
struct MemoryInner {
    departments: HashMap<Uuid, Department>,
    /// department_id → user_id 集合
    members: HashMap<Uuid, BTreeSet<Uuid>>,
    /// user_id → 主部门
    user_primary: HashMap<Uuid, Uuid>,
    /// 种子 / 已同步的用户（无外部 UserStore 时的成员校验来源）
    users: HashMap<Uuid, StoredUser>,
    migrations: HashSet<String>,
    audit: Vec<AuditEntry>,
    next_audit_id: i64,
}

impl MemoryInner {
    fn new() -> Self {
        Self {
            next_audit_id: 1,
            ..Default::default()
        }
    }
}

pub struct MemoryDepartmentStore {
    inner: Mutex<MemoryInner>,
    user_store: Option<Arc<dyn UserStore>>,
}

impl Default for MemoryDepartmentStore {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryDepartmentStore {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(MemoryInner::new()),
            user_store: None,
        }
    }

    /// 共享用户目录：写操作可把 `users.department` 文本缓存同步回用户存储。
    pub fn with_user_store(store: Arc<dyn UserStore>) -> Self {
        Self {
            inner: Mutex::new(MemoryInner::new()),
            user_store: Some(store),
        }
    }

    /// 从用户目录种子化（等价于启动时回填一次）。
    pub fn seeded(users: &[StoredUser]) -> Self {
        let store = Self::new();
        store.run_backfill(users);
        store
    }

    fn run_backfill(&self, users: &[StoredUser]) -> bool {
        let mut inner = self.inner.lock().unwrap();
        if inner.migrations.contains(BACKFILL_MIGRATION) {
            return false;
        }
        let now = now_ms();
        let mut top_by_key: HashMap<String, Uuid> = HashMap::new();
        for user in users {
            inner.users.insert(user.id, user.clone());
            let name = user.department.trim();
            if name.is_empty() {
                continue;
            }
            let key = name.to_lowercase();
            let dept_id = match top_by_key.get(&key) {
                Some(id) => *id,
                None => {
                    let id = Uuid::new_v4();
                    inner.departments.insert(
                        id,
                        Department {
                            id,
                            parent_id: None,
                            name: name.to_string(),
                            sort_order: 0,
                            manager_user_id: None,
                            source: "migrated".into(),
                            status: "active".into(),
                            created_at: now,
                            updated_at: now,
                        },
                    );
                    top_by_key.insert(key, id);
                    id
                }
            };
            inner.members.entry(dept_id).or_default().insert(user.id);
            inner.user_primary.insert(user.id, dept_id);
        }
        inner.migrations.insert(BACKFILL_MIGRATION.into());
        true
    }

    fn snapshot(&self) -> Vec<Department> {
        self.inner
            .lock()
            .unwrap()
            .departments
            .values()
            .cloned()
            .collect()
    }

    async fn lookup_user(&self, id: Uuid) -> Result<Option<StoredUser>, DepartmentError> {
        if let Some(store) = &self.user_store {
            store
                .get_by_id(id)
                .await
                .map_err(|e| DepartmentError::Backend(e.to_string()))
        } else {
            Ok(self.inner.lock().unwrap().users.get(&id).cloned())
        }
    }

    /// 将 `users.department` 文本缓存同步到用户存储（内存近似同事务）。
    async fn sync_text(&self, pairs: Vec<(Uuid, String)>) -> Result<(), DepartmentError> {
        if pairs.is_empty() {
            return Ok(());
        }
        {
            let mut inner = self.inner.lock().unwrap();
            for (user_id, text) in &pairs {
                if let Some(u) = inner.users.get_mut(user_id) {
                    u.department = text.clone();
                }
            }
        }
        if let Some(store) = &self.user_store {
            for (user_id, text) in pairs {
                let patch = ProfilePatch {
                    department: Some(text),
                    ..Default::default()
                };
                store
                    .apply_profile_patch(user_id, &patch)
                    .await
                    .map_err(|e| DepartmentError::Backend(e.to_string()))?;
            }
        }
        Ok(())
    }
}

fn push_audit(
    inner: &mut MemoryInner,
    actor: Option<Uuid>,
    action: &str,
    target_id: Option<Uuid>,
    before: Option<Value>,
    after: Option<Value>,
) {
    let id = inner.next_audit_id;
    inner.next_audit_id += 1;
    inner.audit.push(AuditEntry {
        id,
        actor_id: actor,
        action: action.into(),
        target_id,
        before,
        after,
        created_at: now_ms(),
    });
}

fn check_sibling(
    index: &TreeIndex,
    parent_id: Option<Uuid>,
    name: &str,
    exclude: Option<Uuid>,
) -> Result<(), DepartmentError> {
    if index.has_sibling_name(parent_id, name, exclude) {
        return Err(DepartmentError::DepartmentNameTaken);
    }
    Ok(())
}

/// 去重且保留首次出现顺序（主部门缺省取“集合第一个”）。
fn dedup_ids(ids: &[Uuid]) -> Vec<Uuid> {
    let mut seen = HashSet::new();
    ids.iter().copied().filter(|id| seen.insert(*id)).collect()
}

#[async_trait]
impl DepartmentStore for MemoryDepartmentStore {
    async fn tree(&self) -> Result<Vec<DepartmentNode>, DepartmentError> {
        let (departments, relations) = {
            let inner = self.inner.lock().unwrap();
            let departments: Vec<Department> = inner.departments.values().cloned().collect();
            let relations: Vec<(Uuid, Uuid)> = inner
                .members
                .iter()
                .flat_map(|(dept, users)| users.iter().map(move |u| (*u, *dept)))
                .collect();
            (departments, relations)
        };
        let (direct, total) = member_counts(&departments, &relations);
        Ok(build_forest(&departments, &direct, &total))
    }

    async fn list_flat(&self) -> Result<Vec<Department>, DepartmentError> {
        let mut departments = self.snapshot();
        departments.sort_by(|a, b| {
            a.sort_order
                .cmp(&b.sort_order)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(departments)
    }

    async fn get(&self, id: Uuid) -> Result<Option<Department>, DepartmentError> {
        Ok(self.inner.lock().unwrap().departments.get(&id).cloned())
    }

    async fn get_detail(&self, id: Uuid) -> Result<Option<DepartmentDetail>, DepartmentError> {
        let departments = self.snapshot();
        let Some(department) = departments.iter().find(|d| d.id == id).cloned() else {
            return Ok(None);
        };
        let index = TreeIndex::new(&departments);
        Ok(Some(DepartmentDetail {
            department,
            path_names: index.path_names(id),
        }))
    }

    async fn members(
        &self,
        id: Uuid,
        recursive: bool,
        limit: usize,
        offset: usize,
    ) -> Result<(Vec<Uuid>, usize), DepartmentError> {
        let inner = self.inner.lock().unwrap();
        if !inner.departments.contains_key(&id) {
            return Err(DepartmentError::NotFound);
        }
        let departments: Vec<Department> = inner.departments.values().cloned().collect();
        let index = TreeIndex::new(&departments);
        let scope: HashSet<Uuid> = if recursive {
            index.subtree(id)
        } else {
            HashSet::from([id])
        };
        let mut users: BTreeSet<Uuid> = BTreeSet::new();
        for dept in scope {
            if let Some(set) = inner.members.get(&dept) {
                users.extend(set.iter().copied());
            }
        }
        let total = users.len();
        let page = users.into_iter().skip(offset).take(limit).collect();
        Ok((page, total))
    }

    async fn audit(&self, limit: usize, offset: usize) -> Result<Vec<AuditEntry>, DepartmentError> {
        let inner = self.inner.lock().unwrap();
        let mut entries = inner.audit.clone();
        entries.sort_by_key(|e| std::cmp::Reverse(e.id));
        Ok(entries.into_iter().skip(offset).take(limit).collect())
    }

    async fn user_department_map(
        &self,
    ) -> Result<HashMap<Uuid, UserDepartmentInfo>, DepartmentError> {
        let inner = self.inner.lock().unwrap();
        let departments: Vec<Department> = inner.departments.values().cloned().collect();
        let index = TreeIndex::new(&departments);
        let mut map = HashMap::new();
        for (user_id, dept_id) in &inner.user_primary {
            if index.contains(*dept_id) {
                map.insert(
                    *user_id,
                    UserDepartmentInfo {
                        department_id: *dept_id,
                        path: index.path_names(*dept_id).join("/"),
                    },
                );
            }
        }
        Ok(map)
    }

    async fn create(
        &self,
        actor: Option<Uuid>,
        req: &CreateDepartmentRequest,
    ) -> Result<Department, DepartmentError> {
        let name = clean_name(&req.name)?;
        let mut inner = self.inner.lock().unwrap();
        let departments: Vec<Department> = inner.departments.values().cloned().collect();
        let index = TreeIndex::new(&departments);
        if let Some(parent_id) = req.parent_id {
            if !index.contains(parent_id) {
                return Err(DepartmentError::InvalidParent);
            }
            let parent_depth = index
                .depth(parent_id)
                .ok_or(DepartmentError::InvalidParent)?;
            // 新叶子 height = 1
            if parent_depth + 1 + 1 > MAX_DEPTH {
                return Err(DepartmentError::DepthExceeded);
            }
        }
        check_sibling(&index, req.parent_id, &name, None)?;

        let id = Uuid::new_v4();
        let now = now_ms();
        let department = Department {
            id,
            parent_id: req.parent_id,
            name,
            sort_order: req.sort_order.unwrap_or(0),
            manager_user_id: req.manager_user_id,
            source: "manual".into(),
            status: "active".into(),
            created_at: now,
            updated_at: now,
        };
        inner.departments.insert(id, department.clone());
        push_audit(
            &mut inner,
            actor,
            "create",
            Some(id),
            None,
            serde_json::to_value(&department).ok(),
        );
        Ok(department)
    }

    async fn update(
        &self,
        actor: Option<Uuid>,
        id: Uuid,
        req: &UpdateDepartmentRequest,
    ) -> Result<Department, DepartmentError> {
        let (updated, sync) = {
            let mut inner = self.inner.lock().unwrap();
            let existing = inner
                .departments
                .get(&id)
                .cloned()
                .ok_or(DepartmentError::NotFound)?;
            let departments: Vec<Department> = inner.departments.values().cloned().collect();
            let index = TreeIndex::new(&departments);

            let mut new = existing.clone();
            if let Some(raw) = &req.name {
                let name = clean_name(raw)?;
                check_sibling(&index, new.parent_id, &name, Some(id))?;
                new.name = name;
            }
            if let Some(sort_order) = req.sort_order {
                new.sort_order = sort_order;
            }
            if let Some(manager) = req.manager_user_id {
                new.manager_user_id = manager;
            }
            new.updated_at = now_ms();
            inner.departments.insert(id, new.clone());

            let mut sync = Vec::new();
            if new.name != existing.name {
                for (user_id, dept_id) in &inner.user_primary {
                    if *dept_id == id {
                        sync.push((*user_id, new.name.clone()));
                    }
                }
            }
            push_audit(
                &mut inner,
                actor,
                "rename",
                Some(id),
                serde_json::to_value(&existing).ok(),
                serde_json::to_value(&new).ok(),
            );
            (new, sync)
        };
        self.sync_text(sync).await?;
        Ok(updated)
    }

    async fn delete(&self, actor: Option<Uuid>, id: Uuid) -> Result<(), DepartmentError> {
        let mut inner = self.inner.lock().unwrap();
        let existing = inner
            .departments
            .get(&id)
            .cloned()
            .ok_or(DepartmentError::NotFound)?;
        let has_children = inner.departments.values().any(|d| d.parent_id == Some(id));
        let has_members = inner
            .members
            .get(&id)
            .map(|set| !set.is_empty())
            .unwrap_or(false);
        if has_children || has_members {
            return Err(DepartmentError::DepartmentNotEmpty);
        }
        inner.departments.remove(&id);
        inner.members.remove(&id);
        push_audit(
            &mut inner,
            actor,
            "delete",
            Some(id),
            serde_json::to_value(&existing).ok(),
            None,
        );
        Ok(())
    }

    async fn move_department(
        &self,
        actor: Option<Uuid>,
        id: Uuid,
        req: &MoveDepartmentRequest,
    ) -> Result<Department, DepartmentError> {
        let mut inner = self.inner.lock().unwrap();
        let existing = inner
            .departments
            .get(&id)
            .cloned()
            .ok_or(DepartmentError::NotFound)?;
        let departments: Vec<Department> = inner.departments.values().cloned().collect();
        let index = TreeIndex::new(&departments);

        if let Some(parent_id) = req.parent_id {
            if !index.contains(parent_id) {
                return Err(DepartmentError::InvalidParent);
            }
            if parent_id == id || index.subtree(id).contains(&parent_id) {
                return Err(DepartmentError::Cycle);
            }
            let parent_depth = index
                .depth(parent_id)
                .ok_or(DepartmentError::InvalidParent)?;
            if parent_depth + 1 + index.height(id) > MAX_DEPTH {
                return Err(DepartmentError::DepthExceeded);
            }
        } else if index.height(id) > MAX_DEPTH {
            return Err(DepartmentError::DepthExceeded);
        }
        check_sibling(&index, req.parent_id, &existing.name, Some(id))?;

        let mut new = existing.clone();
        new.parent_id = req.parent_id;
        if let Some(sort_order) = req.sort_order {
            new.sort_order = sort_order;
        }
        new.updated_at = now_ms();
        inner.departments.insert(id, new.clone());
        push_audit(
            &mut inner,
            actor,
            "move",
            Some(id),
            serde_json::to_value(&existing).ok(),
            serde_json::to_value(&new).ok(),
        );
        Ok(new)
    }

    async fn merge(
        &self,
        actor: Option<Uuid>,
        id: Uuid,
        req: &MergeDepartmentRequest,
    ) -> Result<(), DepartmentError> {
        let (sync, target_name) = {
            let mut inner = self.inner.lock().unwrap();
            let source = inner
                .departments
                .get(&id)
                .cloned()
                .ok_or(DepartmentError::NotFound)?;
            let target = inner
                .departments
                .get(&req.target_id)
                .cloned()
                .ok_or(DepartmentError::NotFound)?;
            let departments: Vec<Department> = inner.departments.values().cloned().collect();
            let index = TreeIndex::new(&departments);
            if req.target_id == id || index.subtree(id).contains(&req.target_id) {
                return Err(DepartmentError::Cycle);
            }

            // 目标下已有同名子部门 → 整体拒绝并返回冲突列表。
            let target_children: HashSet<String> = inner
                .departments
                .values()
                .filter(|d| d.parent_id == Some(req.target_id))
                .map(|d| d.name.to_lowercase())
                .collect();
            let mut conflicts: Vec<String> = inner
                .departments
                .values()
                .filter(|d| d.parent_id == Some(id))
                .filter(|d| target_children.contains(&d.name.to_lowercase()))
                .map(|d| d.name.clone())
                .collect();
            conflicts.sort();
            conflicts.dedup();
            if !conflicts.is_empty() {
                return Err(DepartmentError::MergeConflict(conflicts));
            }

            // 子部门挂到目标下
            let child_ids: Vec<Uuid> = inner
                .departments
                .values()
                .filter(|d| d.parent_id == Some(id))
                .map(|d| d.id)
                .collect();
            for child in child_ids {
                if let Some(d) = inner.departments.get_mut(&child) {
                    d.parent_id = Some(req.target_id);
                    d.updated_at = now_ms();
                }
            }

            // 成员迁移：复制到目标并删除源关系
            let source_members: Vec<Uuid> = inner
                .members
                .get(&id)
                .map(|set| set.iter().copied().collect())
                .unwrap_or_default();
            if !source_members.is_empty() {
                let target_members = inner.members.entry(req.target_id).or_default();
                for user_id in &source_members {
                    target_members.insert(*user_id);
                }
            }
            let primary_users: Vec<Uuid> = inner
                .user_primary
                .iter()
                .filter(|(_, dept)| **dept == id)
                .map(|(user, _)| *user)
                .collect();
            for user_id in &primary_users {
                inner.user_primary.insert(*user_id, req.target_id);
            }
            inner.members.remove(&id);
            inner.departments.remove(&id);
            push_audit(
                &mut inner,
                actor,
                "merge",
                Some(id),
                serde_json::to_value(&source).ok(),
                Some(serde_json::json!({ "target_id": req.target_id })),
            );
            let sync = primary_users
                .into_iter()
                .map(|user_id| (user_id, target.name.clone()))
                .collect();
            (sync, target.name)
        };
        let _ = target_name;
        self.sync_text(sync).await?;
        Ok(())
    }

    async fn set_user_departments(
        &self,
        actor: Option<Uuid>,
        user_id: Uuid,
        req: &SetUserDepartmentsRequest,
    ) -> Result<UserDepartmentAssignment, DepartmentError> {
        let user = self
            .lookup_user(user_id)
            .await?
            .ok_or(DepartmentError::NotFound)?;
        if user.status != UserStatus::Active {
            return Err(DepartmentError::InvalidInput("user_not_active".into()));
        }

        let mut department_ids = req.department_ids.clone();
        department_ids = dedup_ids(&department_ids);

        {
            let inner = self.inner.lock().unwrap();
            for id in &department_ids {
                if !inner.departments.contains_key(id) {
                    return Err(DepartmentError::DepartmentNotFound);
                }
            }
        }

        let primary_id = if department_ids.is_empty() {
            None
        } else {
            match req.primary_id {
                Some(id) if department_ids.contains(&id) => Some(id),
                Some(_) => return Err(DepartmentError::PrimaryRequired),
                None => Some(department_ids[0]),
            }
        };

        let text = {
            let mut inner = self.inner.lock().unwrap();
            let before = serde_json::json!({
                "department_ids": inner
                    .members
                    .iter()
                    .filter(|(_, set)| set.contains(&user_id))
                    .map(|(dept, _)| *dept)
                    .collect::<Vec<_>>(),
                "primary_id": inner.user_primary.get(&user_id),
            });

            for set in inner.members.values_mut() {
                set.remove(&user_id);
            }
            inner.members.retain(|_, set| !set.is_empty());
            inner.user_primary.remove(&user_id);
            for dept in &department_ids {
                inner.members.entry(*dept).or_default().insert(user_id);
            }
            if let Some(primary) = primary_id {
                inner.user_primary.insert(user_id, primary);
            }
            let text = primary_id
                .and_then(|dept| inner.departments.get(&dept).map(|d| d.name.clone()))
                .unwrap_or_default();
            if let Some(u) = inner.users.get_mut(&user_id) {
                u.department = text.clone();
            }
            let after = serde_json::json!({
                "department_ids": department_ids,
                "primary_id": primary_id,
            });
            push_audit(
                &mut inner,
                actor,
                "assign",
                Some(user_id),
                Some(before),
                Some(after),
            );
            text
        };

        self.sync_text(vec![(user_id, text)]).await?;
        Ok(UserDepartmentAssignment {
            department_ids,
            primary_id,
        })
    }

    async fn backfill(&self, users: &[StoredUser]) -> Result<bool, DepartmentError> {
        Ok(self.run_backfill(users))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::crypto::SeedCipher;
    use crate::auth::store::MemoryUserStore;
    use crate::auth::UserProfile;
    use protocol::api::{UserSource, UserStatus};

    fn user(id: u128, username: &str, department: &str) -> StoredUser {
        let mut u = StoredUser::from_profile(&UserProfile {
            id: Uuid::from_u128(id),
            username: username.into(),
            display_name: username.into(),
            department: department.into(),
            ldap: None,
            roles: vec![],
        });
        u.source = UserSource::Ldap;
        u.status = UserStatus::Active;
        u
    }

    async fn memory_with_users(
        users: Vec<StoredUser>,
    ) -> (Arc<MemoryUserStore>, Arc<MemoryDepartmentStore>) {
        let user_store = Arc::new(MemoryUserStore::new(SeedCipher::random()));
        for u in &users {
            user_store.upsert_profile(u).await.unwrap();
        }
        let departments = Arc::new(MemoryDepartmentStore::with_user_store(user_store.clone()));
        departments.backfill(&users).await.unwrap();
        (user_store, departments)
    }

    fn create_req(name: &str, parent: Option<Uuid>) -> CreateDepartmentRequest {
        CreateDepartmentRequest {
            parent_id: parent,
            name: name.into(),
            sort_order: None,
            manager_user_id: None,
        }
    }

    fn assign(ids: Vec<Uuid>, primary: Option<Uuid>) -> SetUserDepartmentsRequest {
        SetUserDepartmentsRequest {
            department_ids: ids,
            primary_id: primary,
        }
    }

    #[tokio::test]
    async fn tree_build_and_member_counts() {
        let (_users, depts) = memory_with_users(vec![
            user(1, "a", "研发部"),
            user(2, "b", "研发部"),
            user(3, "c", "产品部"),
        ])
        .await;
        let roots = depts.tree().await.unwrap();
        assert_eq!(roots.len(), 2);
        let rd = roots.iter().find(|n| n.name == "研发部").unwrap();
        assert_eq!(rd.member_count, 2);
        assert_eq!(rd.total_member_count, 2);
        let pd = roots.iter().find(|n| n.name == "产品部").unwrap();
        assert_eq!(pd.member_count, 1);
    }

    #[tokio::test]
    async fn cycle_and_depth_validation() {
        let (_users, depts) = memory_with_users(vec![]).await;
        let root = depts.create(None, &create_req("root", None)).await.unwrap();
        let a = depts
            .create(None, &create_req("a", Some(root.id)))
            .await
            .unwrap();
        let b = depts
            .create(None, &create_req("b", Some(a.id)))
            .await
            .unwrap();

        // 移动到自身 / 子树 → cycle
        assert!(matches!(
            depts
                .move_department(
                    None,
                    root.id,
                    &MoveDepartmentRequest {
                        parent_id: Some(root.id),
                        sort_order: None
                    }
                )
                .await,
            Err(DepartmentError::Cycle)
        ));
        assert!(matches!(
            depts
                .move_department(
                    None,
                    root.id,
                    &MoveDepartmentRequest {
                        parent_id: Some(b.id),
                        sort_order: None
                    }
                )
                .await,
            Err(DepartmentError::Cycle)
        ));

        // 构造高度 5 的子树，移入 depth=3 的父节点 → depth_exceeded
        let other = depts
            .create(None, &create_req("other", None))
            .await
            .unwrap();
        let mut parent = other.id;
        for i in 0..3 {
            let d = depts
                .create(None, &create_req(&format!("p{i}"), Some(parent)))
                .await
                .unwrap();
            parent = d.id;
        }
        // parent 此时 depth=3；root 子树高度 = 3（root→a→b）
        // 再给 root 加一条长链，使高度 = 5
        let mut leaf = b.id;
        for i in 0..2 {
            let d = depts
                .create(None, &create_req(&format!("leaf{i}"), Some(leaf)))
                .await
                .unwrap();
            leaf = d.id;
        }
        assert_eq!(
            depts
                .move_department(
                    None,
                    root.id,
                    &MoveDepartmentRequest {
                        parent_id: Some(parent),
                        sort_order: None
                    }
                )
                .await
                .unwrap_err()
                .message(),
            "depth_exceeded"
        );
        // 原结构不变
        assert_eq!(depts.get(root.id).await.unwrap().unwrap().parent_id, None);
    }

    #[tokio::test]
    async fn duplicate_name_is_case_insensitive() {
        let (_users, depts) = memory_with_users(vec![]).await;
        let root = depts.create(None, &create_req("root", None)).await.unwrap();
        depts
            .create(None, &create_req("HR", Some(root.id)))
            .await
            .unwrap();
        assert!(matches!(
            depts.create(None, &create_req("hr", Some(root.id))).await,
            Err(DepartmentError::DepartmentNameTaken)
        ));
        // 不同父级可同名
        let other = depts
            .create(None, &create_req("other", None))
            .await
            .unwrap();
        depts
            .create(None, &create_req("HR", Some(other.id)))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn primary_department_rules() {
        let (users, depts) = memory_with_users(vec![user(1, "u1", "")]).await;
        let a = depts.create(None, &create_req("A", None)).await.unwrap();
        let b = depts.create(None, &create_req("B", None)).await.unwrap();

        // 缺省主部门 = 集合第一项
        let result = depts
            .set_user_departments(None, Uuid::from_u128(1), &assign(vec![a.id, b.id], None))
            .await
            .unwrap();
        assert_eq!(result.primary_id, Some(a.id));

        // 指定不在集合内 → primary_required
        assert!(matches!(
            depts
                .set_user_departments(None, Uuid::from_u128(1), &assign(vec![a.id], Some(b.id)))
                .await,
            Err(DepartmentError::PrimaryRequired)
        ));

        // 空集合清空关系与文本
        depts
            .set_user_departments(None, Uuid::from_u128(1), &assign(vec![], None))
            .await
            .unwrap();
        assert!(depts.user_department_map().await.unwrap().is_empty());
        let stored = users.get_by_id(Uuid::from_u128(1)).await.unwrap().unwrap();
        assert_eq!(stored.department, "");
    }

    #[tokio::test]
    async fn rename_and_merge_sync_user_text() {
        let (users, depts) = memory_with_users(vec![user(1, "u1", "研发部")]).await;
        let rd = depts
            .list_flat()
            .await
            .unwrap()
            .into_iter()
            .find(|d| d.name == "研发部")
            .unwrap();

        // 改名 → users.department 同步
        depts
            .update(
                None,
                rd.id,
                &UpdateDepartmentRequest {
                    name: Some("技术部".into()),
                    sort_order: None,
                    manager_user_id: None,
                },
            )
            .await
            .unwrap();
        let stored = users.get_by_id(Uuid::from_u128(1)).await.unwrap().unwrap();
        assert_eq!(stored.department, "技术部");
        let map = depts.user_department_map().await.unwrap();
        assert_eq!(map[&Uuid::from_u128(1)].path, "技术部");

        // 合并到目标 → 主部门切到目标，文本同步
        let target = depts
            .create(None, &create_req("平台部", None))
            .await
            .unwrap();
        depts
            .merge(
                None,
                rd.id,
                &MergeDepartmentRequest {
                    target_id: target.id,
                },
            )
            .await
            .unwrap();
        let stored = users.get_by_id(Uuid::from_u128(1)).await.unwrap().unwrap();
        assert_eq!(stored.department, "平台部");
        let map = depts.user_department_map().await.unwrap();
        assert_eq!(map[&Uuid::from_u128(1)].department_id, target.id);
    }

    #[tokio::test]
    async fn merge_conflict_rejects_without_partial_migration() {
        let (_users, depts) = memory_with_users(vec![]).await;
        let source = depts.create(None, &create_req("src", None)).await.unwrap();
        let target = depts.create(None, &create_req("dst", None)).await.unwrap();
        depts
            .create(None, &create_req("team", Some(source.id)))
            .await
            .unwrap();
        depts
            .create(None, &create_req("team", Some(target.id)))
            .await
            .unwrap();

        let err = depts
            .merge(
                None,
                source.id,
                &MergeDepartmentRequest {
                    target_id: target.id,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, DepartmentError::MergeConflict(_)));
        assert!(
            depts.get(source.id).await.unwrap().is_some(),
            "源部门不应被部分迁移"
        );
        let child = depts
            .list_flat()
            .await
            .unwrap()
            .into_iter()
            .find(|d| d.name == "team" && d.parent_id == Some(source.id));
        assert!(child.is_some(), "源子部门应保持原父级");
    }

    #[tokio::test]
    async fn backfill_is_idempotent_and_does_not_create_new_users_departments() {
        let users = vec![
            user(1, "a", "IT"),
            user(2, "b", " IT "),
            user(3, "c", "HR"),
            user(4, "d", ""),
        ];
        let depts = MemoryDepartmentStore::new();
        assert!(depts.backfill(&users).await.unwrap());
        assert_eq!(depts.list_flat().await.unwrap().len(), 2);
        assert!(!depts.backfill(&users).await.unwrap(), "第二次应跳过");

        // 回填后新增用户不自动建部门
        let mut late = users.clone();
        late.push(user(5, "e", "Sales"));
        assert!(!depts.backfill(&late).await.unwrap());
        assert_eq!(depts.list_flat().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn concurrent_moves_keep_tree_acyclic() {
        let (_users, depts) = memory_with_users(vec![]).await;
        let a = depts.create(None, &create_req("A", None)).await.unwrap();
        let b = depts.create(None, &create_req("B", None)).await.unwrap();

        let d1 = depts.clone();
        let d2 = depts.clone();
        let (r1, r2) = tokio::join!(
            async move {
                d1.move_department(
                    None,
                    a.id,
                    &MoveDepartmentRequest {
                        parent_id: Some(b.id),
                        sort_order: None,
                    },
                )
                .await
            },
            async move {
                d2.move_department(
                    None,
                    b.id,
                    &MoveDepartmentRequest {
                        parent_id: Some(a.id),
                        sort_order: None,
                    },
                )
                .await
            }
        );
        let ok_count = [r1.is_ok(), r2.is_ok()].iter().filter(|x| **x).count();
        assert_eq!(ok_count, 1, "并发反向移动最多一个成功");
        // 树仍无环：能正常构建且两节点之一是另一个的子节点
        let flat = depts.list_flat().await.unwrap();
        let node_a = flat.iter().find(|d| d.id == a.id).unwrap();
        let node_b = flat.iter().find(|d| d.id == b.id).unwrap();
        assert!(
            node_a.parent_id == Some(b.id) || node_b.parent_id == Some(a.id),
            "应形成单边父子关系"
        );
    }
}
