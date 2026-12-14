//! 用户目录 + TOTP 种子 + 本地账号凭据持久化抽象 — FR-AUTH-03 / FR-AUTH-06
//!
//! `UserStore` trait 定义契约；两种实现：
//! - `MemoryUserStore`：内存版（开发/测试；种子同样加密后存放，加密路径一致）
//! - `store_pg::PgUserStore`：PostgreSQL 版（生产）
//!
//! 种子加解密封装在实现内部（持有 `SeedCipher`），上层永远只见明文种子。
//!
//! 账号来源（source）：
//! - `ldap`：企业目录同步（登录/启动预填充写入；密码校验在企业目录）
//! - `local`：自助注册/管理员创建（密码 argon2id 哈希落库，登录混合认证兜底）
//!
//! 管理员可改字段（status/roles/display_name/密码哈希）经 `apply_admin_patch`
//! / `set_password_hash` 更新；登录同步路径（`upsert_profile`）只刷新目录字段
//! （display_name/department/username），**不覆盖**管理员可改字段。

use crate::auth::crypto::SeedCipher;
use async_trait::async_trait;
use protocol::api::{AdminUserPatch, UserSource, UserStatus};
use std::collections::HashMap;
use std::sync::Mutex;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct StoredUser {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub department: String,
    pub roles: Vec<String>,
    /// 账号来源（ldap = 目录同步；local = 本地注册）
    pub source: UserSource,
    /// 账号状态（active/disabled/pending）
    pub status: UserStatus,
    /// 动码令策略：None = 跟随管理端全局策略；Some(true) = 强制接入；Some(false) = 豁免
    pub mfa_required: Option<bool>,
    /// 动码令绑定提醒已用次数（要求接入但未绑定时递增；绑定成功后清零）
    pub mfa_bind_prompts: u32,
    /// 本地账号密码哈希（argon2id PHC；LDAP 账号为 None）
    pub password_hash: Option<String>,
    // ---- 用户自助资料（仅本人/admin 可改；登录目录同步不覆盖）----
    /// 性别：""（未设置）| male | female
    pub gender: String,
    /// 生日（YYYY-MM-DD；"" = 未设置）
    pub birthday: String,
    /// 手机号（"" = 未设置）
    pub phone: String,
    /// 座机号（"" = 未设置）
    pub landline: String,
    /// 邮箱（"" = 未设置）
    pub email: String,
    /// 职务/职位（通讯录展示；"" = 未设置）
    pub title: String,
    /// 个性签名（"" = 未设置）
    pub bio: String,
    /// 头像："" = 默认字母头像；"/avatars/xx.png" = 系统预置；"data:image/..." = 用户上传
    pub avatar: String,
    /// 头像底色（#rrggbb；"" = 按用户名哈希取色）
    pub avatar_color: String,
    pub created_at: i64,
    pub updated_at: i64,
}

impl StoredUser {
    /// 从主认证返回的画像构造目录条目（时间戳取当前；LDAP 来源默认启用）
    pub fn from_profile(p: &crate::auth::UserProfile) -> Self {
        let now = chrono::Utc::now().timestamp_millis();
        Self {
            id: p.id,
            username: p.username.clone(),
            display_name: p.display_name.clone(),
            department: p.department.clone(),
            roles: p.roles.clone(),
            source: UserSource::Ldap,
            status: UserStatus::Active,
            mfa_required: None,
            mfa_bind_prompts: 0,
            password_hash: None,
            gender: String::new(),
            birthday: String::new(),
            phone: String::new(),
            landline: String::new(),
            email: String::new(),
            title: String::new(),
            bio: String::new(),
            avatar: String::new(),
            avatar_color: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    /// 构造本地注册账号（待审核、无角色；密码哈希由调用方生成）
    pub fn new_local(
        id: Uuid,
        username: &str,
        display_name: &str,
        department: &str,
        password_hash: String,
    ) -> Self {
        let now = chrono::Utc::now().timestamp_millis();
        Self {
            id,
            username: username.to_string(),
            display_name: display_name.to_string(),
            department: department.to_string(),
            roles: Vec::new(),
            source: UserSource::Local,
            status: UserStatus::Pending,
            mfa_required: None,
            mfa_bind_prompts: 0,
            password_hash: Some(password_hash),
            gender: String::new(),
            birthday: String::new(),
            phone: String::new(),
            landline: String::new(),
            email: String::new(),
            title: String::new(),
            bio: String::new(),
            avatar: String::new(),
            avatar_color: String::new(),
            created_at: now,
            updated_at: now,
        }
    }
}

/// 用户自助资料部分更新（None = 不修改；Some("") = 清空该字段）。
/// 与 `AdminUserPatch`（管理员视角）分离：这些字段只属于用户本人。
#[derive(Debug, Clone, Default)]
pub struct ProfilePatch {
    pub display_name: Option<String>,
    pub gender: Option<String>,
    pub birthday: Option<String>,
    pub phone: Option<String>,
    pub landline: Option<String>,
    pub email: Option<String>,
    pub title: Option<String>,
    pub bio: Option<String>,
    pub avatar: Option<String>,
    pub avatar_color: Option<String>,
    /// 部门：用户可在个人中心自行维护（登录同步不再覆盖）
    pub department: Option<String>,
}

impl ProfilePatch {
    /// 是否没有任何字段需要更新
    pub fn is_empty(&self) -> bool {
        self.display_name.is_none()
            && self.gender.is_none()
            && self.birthday.is_none()
            && self.phone.is_none()
            && self.landline.is_none()
            && self.email.is_none()
            && self.title.is_none()
            && self.bio.is_none()
            && self.avatar.is_none()
            && self.avatar_color.is_none()
            && self.department.is_none()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UserStoreError {
    #[error("user not found: {0}")]
    NotFound(Uuid),
    #[error("username already taken: {0}")]
    UsernameTaken(String),
    #[error("store backend error: {0}")]
    Backend(String),
    /// 种子密文无法解密（密钥轮换/丢失/篡改）：调用方应视为“未绑定”并允许重新绑定，
    /// 而不是把用户挡在登录之外。
    #[error("totp secret unreadable: {0}")]
    SecretUnreadable(String),
}

#[async_trait]
pub trait UserStore: Send + Sync {
    async fn get_by_id(&self, id: Uuid) -> Result<Option<StoredUser>, UserStoreError>;

    async fn get_by_username(&self, username: &str) -> Result<Option<StoredUser>, UserStoreError>;

    /// 目录全量列表（按用户名排序；演示页"选择联系人"用）
    async fn list_all(&self) -> Result<Vec<StoredUser>, UserStoreError>;

    /// 目录分页列表（按用户名排序）：keyword 模糊匹配用户名/昵称，返回 (当页, 总数)
    ///
    /// 管理后台用户管理用：用户量大时避免一次性把整张表读进内存。
    async fn list_page(
        &self,
        limit: i64,
        offset: i64,
        keyword: Option<&str>,
    ) -> Result<(Vec<StoredUser>, i64), UserStoreError>;

    /// 写入/更新用户目录条目（主认证通过后调用，保持目录与 LDAP 同步）。
    /// 已存在时只刷新目录字段，不覆盖 roles/status/source/password_hash。
    async fn upsert_profile(&self, user: &StoredUser) -> Result<(), UserStoreError>;

    /// 创建本地注册账号（用户名冲突返回 UsernameTaken）
    async fn create_local(&self, user: &StoredUser) -> Result<(), UserStoreError>;

    /// 管理员部分更新（status/roles/display_name）；返回更新后的条目，不存在返回 None
    async fn apply_admin_patch(
        &self,
        id: Uuid,
        patch: &AdminUserPatch,
    ) -> Result<Option<StoredUser>, UserStoreError>;

    /// 用户自助资料部分更新（本人/admin 经 profile 接口调用）；
    /// 返回更新后的条目，不存在返回 None。登录同步路径（upsert_profile）不触碰这些字段。
    async fn apply_profile_patch(
        &self,
        id: Uuid,
        patch: &ProfilePatch,
    ) -> Result<Option<StoredUser>, UserStoreError>;

    /// 设置本地账号密码哈希（管理员重置密码用）
    async fn set_password_hash(&self, id: Uuid, hash: &str) -> Result<(), UserStoreError>;

    /// 读取 TOTP 种子（明文；实现内部负责加解密）
    async fn get_totp_secret(&self, id: Uuid) -> Result<Option<String>, UserStoreError>;

    /// 存储 TOTP 种子（加密落库；用户必须已存在）
    async fn put_totp_secret(&self, id: Uuid, secret: &str) -> Result<(), UserStoreError>;

    /// 清除 TOTP 绑定（重置流程用）
    async fn delete_totp_secret(&self, id: Uuid) -> Result<(), UserStoreError>;

    /// 动码令绑定提醒计数 +1，返回累计已提醒次数
    async fn incr_bind_prompts(&self, id: Uuid) -> Result<u32, UserStoreError>;

    /// 动码令绑定提醒计数清零（绑定成功 / 管理员重置）
    async fn reset_bind_prompts(&self, id: Uuid) -> Result<(), UserStoreError>;
}

// ==================== 内存实现 ====================

pub struct MemoryUserStore {
    cipher: SeedCipher,
    users: Mutex<HashMap<Uuid, StoredUser>>,
    /// user_id → 加密种子（base64）—— 内存中也保持密文形态
    secrets: Mutex<HashMap<Uuid, String>>,
}

impl MemoryUserStore {
    pub fn new(cipher: SeedCipher) -> Self {
        Self {
            cipher,
            users: Mutex::new(HashMap::new()),
            secrets: Mutex::new(HashMap::new()),
        }
    }

    /// 测试辅助：查看底层存储的密文（验证"不以明文落库"）
    pub fn raw_secret(&self, id: &Uuid) -> Option<String> {
        self.secrets.lock().unwrap().get(id).cloned()
    }
}

#[async_trait]
impl UserStore for MemoryUserStore {
    async fn get_by_id(&self, id: Uuid) -> Result<Option<StoredUser>, UserStoreError> {
        Ok(self.users.lock().unwrap().get(&id).cloned())
    }

    async fn get_by_username(&self, username: &str) -> Result<Option<StoredUser>, UserStoreError> {
        Ok(self
            .users
            .lock()
            .unwrap()
            .values()
            .find(|u| u.username == username)
            .cloned())
    }

    async fn list_all(&self) -> Result<Vec<StoredUser>, UserStoreError> {
        let mut all: Vec<StoredUser> = self.users.lock().unwrap().values().cloned().collect();
        all.sort_by(|a, b| a.username.cmp(&b.username));
        Ok(all)
    }

    async fn list_page(
        &self,
        limit: i64,
        offset: i64,
        keyword: Option<&str>,
    ) -> Result<(Vec<StoredUser>, i64), UserStoreError> {
        let kw = keyword
            .map(|k| k.trim().to_lowercase())
            .filter(|k| !k.is_empty());
        let mut all: Vec<StoredUser> = self
            .users
            .lock()
            .unwrap()
            .values()
            .filter(|u| match &kw {
                Some(k) => {
                    u.username.to_lowercase().contains(k)
                        || u.display_name.to_lowercase().contains(k)
                }
                None => true,
            })
            .cloned()
            .collect();
        all.sort_by(|a, b| a.username.cmp(&b.username));
        let total = all.len() as i64;
        let page = all
            .into_iter()
            .skip(offset.max(0) as usize)
            .take(limit.max(0) as usize)
            .collect();
        Ok((page, total))
    }

    async fn upsert_profile(&self, user: &StoredUser) -> Result<(), UserStoreError> {
        let mut users = self.users.lock().unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        match users.get(&user.id) {
            // 登录同步路径：只刷新目录字段（username/display_name）；
            // department 由用户/管理员在资料接口维护，同步不覆盖；
            // roles/source/status/password_hash 及资料字段同样保留
            Some(existing) => {
                let mut e = existing.clone();
                e.username = user.username.clone();
                e.display_name = user.display_name.clone();
                e.updated_at = now;
                users.insert(user.id, e);
            }
            None => {
                let mut e = user.clone();
                e.created_at = now;
                e.updated_at = now;
                users.insert(user.id, e);
            }
        }
        Ok(())
    }

    async fn create_local(&self, user: &StoredUser) -> Result<(), UserStoreError> {
        let mut users = self.users.lock().unwrap();
        if users.values().any(|u| u.username == user.username) {
            return Err(UserStoreError::UsernameTaken(user.username.clone()));
        }
        let now = chrono::Utc::now().timestamp_millis();
        let mut e = user.clone();
        e.created_at = now;
        e.updated_at = now;
        users.insert(e.id, e);
        Ok(())
    }

    async fn apply_admin_patch(
        &self,
        id: Uuid,
        patch: &AdminUserPatch,
    ) -> Result<Option<StoredUser>, UserStoreError> {
        let mut users = self.users.lock().unwrap();
        let Some(e) = users.get_mut(&id) else {
            return Ok(None);
        };
        if let Some(status) = patch.status {
            e.status = status;
        }
        if let Some(roles) = &patch.roles {
            e.roles = roles.clone();
        }
        if let Some(name) = &patch.display_name {
            e.display_name = name.clone();
        }
        // 动码令策略：follow/required/exempt 显式三态；字段缺省不修改
        if let Some(mfa) = patch.mfa_required {
            e.mfa_required = mfa.to_override();
        }
        e.updated_at = chrono::Utc::now().timestamp_millis();
        Ok(Some(e.clone()))
    }

    async fn apply_profile_patch(
        &self,
        id: Uuid,
        patch: &ProfilePatch,
    ) -> Result<Option<StoredUser>, UserStoreError> {
        let mut users = self.users.lock().unwrap();
        let Some(e) = users.get_mut(&id) else {
            return Ok(None);
        };
        // Some(x) = 写入（含清空语义 Some("")）；None = 不触碰
        if let Some(v) = &patch.display_name {
            e.display_name = v.clone();
        }
        if let Some(v) = &patch.gender {
            e.gender = v.clone();
        }
        if let Some(v) = &patch.birthday {
            e.birthday = v.clone();
        }
        if let Some(v) = &patch.phone {
            e.phone = v.clone();
        }
        if let Some(v) = &patch.landline {
            e.landline = v.clone();
        }
        if let Some(v) = &patch.email {
            e.email = v.clone();
        }
        if let Some(v) = &patch.title {
            e.title = v.clone();
        }
        if let Some(v) = &patch.bio {
            e.bio = v.clone();
        }
        if let Some(v) = &patch.avatar {
            e.avatar = v.clone();
        }
        if let Some(v) = &patch.avatar_color {
            e.avatar_color = v.clone();
        }
        if let Some(v) = &patch.department {
            e.department = v.clone();
        }
        e.updated_at = chrono::Utc::now().timestamp_millis();
        Ok(Some(e.clone()))
    }

    async fn set_password_hash(&self, id: Uuid, hash: &str) -> Result<(), UserStoreError> {
        let mut users = self.users.lock().unwrap();
        match users.get_mut(&id) {
            Some(e) => {
                e.password_hash = Some(hash.to_string());
                e.updated_at = chrono::Utc::now().timestamp_millis();
                Ok(())
            }
            None => Err(UserStoreError::NotFound(id)),
        }
    }

    async fn get_totp_secret(&self, id: Uuid) -> Result<Option<String>, UserStoreError> {
        match self.secrets.lock().unwrap().get(&id).cloned() {
            Some(enc) => self
                .cipher
                .decrypt(id, &enc)
                .map(Some)
                .map_err(|e| UserStoreError::SecretUnreadable(e.to_string())),
            None => Ok(None),
        }
    }

    async fn put_totp_secret(&self, id: Uuid, secret: &str) -> Result<(), UserStoreError> {
        if !self.users.lock().unwrap().contains_key(&id) {
            return Err(UserStoreError::NotFound(id));
        }
        let enc = self
            .cipher
            .encrypt(id, secret)
            .map_err(|e| UserStoreError::Backend(e.to_string()))?;
        self.secrets.lock().unwrap().insert(id, enc);
        Ok(())
    }

    async fn delete_totp_secret(&self, id: Uuid) -> Result<(), UserStoreError> {
        if self.secrets.lock().unwrap().remove(&id).is_none() {
            return Err(UserStoreError::NotFound(id));
        }
        Ok(())
    }

    async fn incr_bind_prompts(&self, id: Uuid) -> Result<u32, UserStoreError> {
        let mut users = self.users.lock().unwrap();
        let u = users.get_mut(&id).ok_or(UserStoreError::NotFound(id))?;
        u.mfa_bind_prompts = u.mfa_bind_prompts.saturating_add(1);
        Ok(u.mfa_bind_prompts)
    }

    async fn reset_bind_prompts(&self, id: Uuid) -> Result<(), UserStoreError> {
        let mut users = self.users.lock().unwrap();
        let u = users.get_mut(&id).ok_or(UserStoreError::NotFound(id))?;
        u.mfa_bind_prompts = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> MemoryUserStore {
        MemoryUserStore::new(SeedCipher::random())
    }

    fn profile(id: Uuid, username: &str) -> crate::auth::UserProfile {
        crate::auth::UserProfile {
            id,
            username: username.into(),
            display_name: format!("{username} display"),
            department: "IT".into(),
            roles: vec!["user".into()],
        }
    }

    #[tokio::test]
    async fn profile_roundtrip() {
        let s = store();
        let uid = Uuid::new_v4();
        s.upsert_profile(&StoredUser::from_profile(&profile(uid, "admin")))
            .await
            .unwrap();
        let by_id = s.get_by_id(uid).await.unwrap().unwrap();
        assert_eq!(by_id.username, "admin");
        let by_name = s.get_by_username("admin").await.unwrap().unwrap();
        assert_eq!(by_name.id, uid);
        assert!(s.get_by_username("nobody").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn list_all_sorted_by_username() {
        let s = store();
        for name in ["zhangming", "admin", "wangfang"] {
            s.upsert_profile(&StoredUser::from_profile(&profile(Uuid::new_v4(), name)))
                .await
                .unwrap();
        }
        let all = s.list_all().await.unwrap();
        let names: Vec<&str> = all.iter().map(|u| u.username.as_str()).collect();
        assert_eq!(names, vec!["admin", "wangfang", "zhangming"]);
    }

    #[tokio::test]
    async fn upsert_preserves_created_at() {
        let s = store();
        let uid = Uuid::new_v4();
        let mut u = StoredUser::from_profile(&profile(uid, "admin"));
        let created = u.created_at;
        s.upsert_profile(&u).await.unwrap();
        u.display_name = "new name".into();
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        s.upsert_profile(&u).await.unwrap();
        let stored = s.get_by_id(uid).await.unwrap().unwrap();
        assert_eq!(stored.created_at, created, "created_at 应保留");
        assert_eq!(stored.display_name, "new name");
        assert!(stored.updated_at >= created);
    }

    /// 登录同步不得覆盖管理员可改字段（角色/状态/来源/密码哈希）
    #[tokio::test]
    async fn upsert_does_not_clobber_admin_fields() {
        let s = store();
        let uid = Uuid::new_v4();
        s.upsert_profile(&StoredUser::from_profile(&profile(uid, "admin")))
            .await
            .unwrap();
        // 管理员调整角色 + 停用
        s.apply_admin_patch(
            uid,
            &AdminUserPatch {
                roles: Some(vec!["hr".into()]),
                status: Some(UserStatus::Disabled),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .unwrap();

        // 模拟 LDAP 再次同步（provider 画像仍带旧角色）
        let mut sync = StoredUser::from_profile(&profile(uid, "admin"));
        sync.display_name = "Admin Renamed".into();
        s.upsert_profile(&sync).await.unwrap();

        let stored = s.get_by_id(uid).await.unwrap().unwrap();
        assert_eq!(stored.roles, vec!["hr".to_string()], "角色不得被同步覆盖");
        assert_eq!(stored.status, UserStatus::Disabled, "状态不得被同步覆盖");
        assert_eq!(stored.display_name, "Admin Renamed", "目录字段应刷新");
    }

    #[tokio::test]
    async fn create_local_and_username_conflict() {
        let s = store();
        let u = StoredUser::new_local(Uuid::new_v4(), "newbie", "新人", "产品部", "hash1".into());
        s.create_local(&u).await.unwrap();
        let stored = s.get_by_username("newbie").await.unwrap().unwrap();
        assert_eq!(stored.source, UserSource::Local);
        assert_eq!(stored.status, UserStatus::Pending);
        assert_eq!(stored.password_hash.as_deref(), Some("hash1"));
        assert!(stored.roles.is_empty());

        // 同名冲突（含与 LDAP 同步用户冲突）
        let dup = StoredUser::new_local(Uuid::new_v4(), "newbie", "x", "y", "h".into());
        assert!(matches!(
            s.create_local(&dup).await,
            Err(UserStoreError::UsernameTaken(_))
        ));
    }

    #[tokio::test]
    async fn admin_patch_and_password_reset() {
        let s = store();
        let uid = Uuid::new_v4();
        s.create_local(&StoredUser::new_local(uid, "u1", "U1", "IT", "old".into()))
            .await
            .unwrap();

        // 审核通过 + 分配角色
        let updated = s
            .apply_admin_patch(
                uid,
                &AdminUserPatch {
                    status: Some(UserStatus::Active),
                    roles: Some(vec!["admin".into()]),
                    display_name: Some("U1 改名".into()),
                    mfa_required: None,
                },
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(updated.status, UserStatus::Active);
        assert_eq!(updated.roles, vec!["admin".to_string()]);
        assert_eq!(updated.display_name, "U1 改名");

        // 重置密码
        s.set_password_hash(uid, "newhash").await.unwrap();
        let stored = s.get_by_id(uid).await.unwrap().unwrap();
        assert_eq!(stored.password_hash.as_deref(), Some("newhash"));

        // 不存在用户 → None / NotFound
        assert!(s
            .apply_admin_patch(Uuid::new_v4(), &AdminUserPatch::default())
            .await
            .unwrap()
            .is_none());
        assert!(matches!(
            s.set_password_hash(Uuid::new_v4(), "x").await,
            Err(UserStoreError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn secret_roundtrip_and_encrypted_at_rest() {
        let s = store();
        let uid = Uuid::new_v4();
        s.upsert_profile(&StoredUser::from_profile(&profile(uid, "admin")))
            .await
            .unwrap();

        let secret = "JBSWY3DPEHPK3PXP";
        s.put_totp_secret(uid, secret).await.unwrap();
        // 落库形态必须是密文
        let raw = s.raw_secret(&uid).unwrap();
        assert_ne!(raw, secret, "种子不得以明文存储");
        assert!(base64_check(&raw));
        // 读取还原明文
        assert_eq!(s.get_totp_secret(uid).await.unwrap().unwrap(), secret);
    }

    fn base64_check(s: &str) -> bool {
        s.chars()
            .all(|c| c.is_alphanumeric() || c == '+' || c == '/' || c == '=')
    }

    #[tokio::test]
    async fn put_secret_requires_existing_user() {
        let s = store();
        let err = s
            .put_totp_secret(Uuid::new_v4(), "secret")
            .await
            .unwrap_err();
        assert!(matches!(err, UserStoreError::NotFound(_)));
    }

    #[tokio::test]
    async fn delete_secret() {
        let s = store();
        let uid = Uuid::new_v4();
        s.upsert_profile(&StoredUser::from_profile(&profile(uid, "admin")))
            .await
            .unwrap();
        s.put_totp_secret(uid, "secret").await.unwrap();
        s.delete_totp_secret(uid).await.unwrap();
        assert!(s.get_totp_secret(uid).await.unwrap().is_none());
        // 重复删除 → NotFound
        assert!(matches!(
            s.delete_totp_secret(uid).await,
            Err(UserStoreError::NotFound(_))
        ));
    }
}
#[cfg(test)]
mod mfa_patch_tests {
    use super::*;

    #[tokio::test]
    async fn admin_patch_mfa_required_tristate() {
        let s = MemoryUserStore::new(SeedCipher::random());
        let uid = Uuid::new_v4();
        s.upsert_profile(&StoredUser::from_profile(&crate::auth::UserProfile {
            id: uid,
            username: "u1".into(),
            display_name: "U1".into(),
            department: "IT".into(),
            roles: vec![],
        }))
        .await
        .unwrap();
        // 初始：跟随全局
        assert_eq!(s.get_by_id(uid).await.unwrap().unwrap().mfa_required, None);
        // 强制
        s.apply_admin_patch(
            uid,
            &protocol::api::AdminUserPatch {
                mfa_required: Some(protocol::api::MfaPolicy::Required),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            s.get_by_id(uid).await.unwrap().unwrap().mfa_required,
            Some(true)
        );
        // 豁免
        s.apply_admin_patch(
            uid,
            &protocol::api::AdminUserPatch {
                mfa_required: Some(protocol::api::MfaPolicy::Exempt),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            s.get_by_id(uid).await.unwrap().unwrap().mfa_required,
            Some(false)
        );
        // 恢复跟随全局
        s.apply_admin_patch(
            uid,
            &protocol::api::AdminUserPatch {
                mfa_required: Some(protocol::api::MfaPolicy::Follow),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(s.get_by_id(uid).await.unwrap().unwrap().mfa_required, None);
        // 字段缺省 → 不修改
        s.apply_admin_patch(
            uid,
            &protocol::api::AdminUserPatch {
                mfa_required: Some(protocol::api::MfaPolicy::Required),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        s.apply_admin_patch(uid, &protocol::api::AdminUserPatch::default())
            .await
            .unwrap();
        assert_eq!(
            s.get_by_id(uid).await.unwrap().unwrap().mfa_required,
            Some(true)
        );
    }
}
