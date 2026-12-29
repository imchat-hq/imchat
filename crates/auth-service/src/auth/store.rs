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
use crate::auth::{AuthProvider, LdapIdentity, LdapSnapshot, UserProfile};
use async_trait::async_trait;
use protocol::api::{AdminUserPatch, UserSource, UserStatus};
use std::collections::{HashMap, HashSet};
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
    pub ldap: Option<LdapIdentity>,
    pub ldap_missing_runs: i32,
    pub ldap_revoked_at: i64,
    pub ldap_revoke_pending: bool,
    /// 动码令策略：None = 跟随管理端全局策略；Some(true) = 强制接入；Some(false) = 豁免
    pub mfa_required: Option<bool>,
    /// 动码令绑定提醒已用次数（要求接入但未绑定时递增；绑定成功后清零）
    pub mfa_bind_prompts: u32,
    /// 本地账号密码哈希（argon2id PHC；LDAP 账号为 None）
    pub password_hash: Option<String>,
    /// 最近一次密码变更时间（unix 毫秒；0 = 从未变更）：用于拒绝变更前签发的 refresh token
    pub password_changed_at: i64,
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
    pub fn effective_status(&self) -> UserStatus {
        if self.ldap_revoke_pending || self.ldap.as_ref().is_some_and(|link| link.disabled) {
            UserStatus::Disabled
        } else {
            self.status
        }
    }

    pub(crate) fn set_directory_disabled(&mut self, disabled: bool) -> bool {
        let Some(ldap) = &mut self.ldap else {
            return false;
        };
        let changed = disabled && !ldap.disabled;
        ldap.disabled = disabled;
        if changed {
            self.ldap_revoked_at = chrono::Utc::now().timestamp_millis();
            self.ldap_revoke_pending = true;
        }
        changed
    }

    pub(crate) fn record_ldap_absence(&mut self) -> bool {
        self.ldap_missing_runs = (self.ldap_missing_runs + 1).min(2);
        self.ldap_missing_runs >= 2 && self.set_directory_disabled(true)
    }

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
            ldap: p.ldap.clone(),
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
            ldap: None,
            ldap_missing_runs: 0,
            ldap_revoked_at: 0,
            ldap_revoke_pending: false,
            mfa_required: None,
            mfa_bind_prompts: 0,
            password_hash: Some(password_hash),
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
            created_at: now,
            updated_at: now,
        }
    }
}

/// 用户自助资料部分更新（None = 不修改；Some("") = 清空该字段）。
/// 与 `AdminUserPatch`（管理员视角）分离：这些字段只属于用户本人；
/// `department` 仅供部门管理内部同步主部门展示文本，个人资料 HTTP 接口不再接受该字段。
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
    /// 部门展示文本缓存：仅由部门管理（管理员调整主部门/改名/合并）内部同步，不接受个人资料接口修改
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

pub(super) fn removes_admin_access(patch: &AdminUserPatch) -> bool {
    patch
        .status
        .is_some_and(|status| status != UserStatus::Active)
        || patch
            .roles
            .as_ref()
            .is_some_and(|roles| !roles.iter().any(|role| role == "admin"))
}

fn is_active_administrator(user: &StoredUser) -> bool {
    user.effective_status() == UserStatus::Active && user.roles.iter().any(|role| role == "admin")
}

fn is_local_administrator(user: &StoredUser) -> bool {
    is_active_administrator(user)
        && user.source == UserSource::Local
        && user
            .password_hash
            .as_deref()
            .is_some_and(|hash| !hash.is_empty())
}

#[derive(Debug, thiserror::Error)]
pub enum UserStoreError {
    #[error("user not found: {0}")]
    NotFound(Uuid),
    #[error("username already taken: {0}")]
    UsernameTaken(String),
    #[error("cannot disable or demote the last active administrator")]
    LastAdministrator,
    #[error("cannot disable or demote the last active local administrator")]
    LastLocalAdministrator,
    #[error("store backend error: {0}")]
    Backend(String),
    /// 种子密文无法解密（密钥轮换/丢失/篡改）：调用方应视为“未绑定”并允许重新绑定，
    /// 而不是把用户挡在登录之外。
    #[error("totp secret unreadable: {0}")]
    SecretUnreadable(String),
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct LdapSyncReport {
    pub last_attempt_at: Option<i64>,
    pub last_success_at: Option<i64>,
    pub seen: usize,
    pub applied: usize,
    pub conflicts: usize,
    pub disabled: usize,
    #[serde(default)]
    pub absence_paused: bool,
    #[serde(default)]
    pub local_admin_available: Option<bool>,
    pub error: Option<String>,
}

impl LdapSyncReport {
    pub(crate) fn due(&self, interval_secs: i64, now: i64) -> bool {
        let interval = if self.error.is_some() {
            interval_secs.min(60)
        } else {
            interval_secs
        };
        self.last_attempt_at
            .is_none_or(|last| now.saturating_sub(last) >= interval)
    }

    pub(crate) fn start(&mut self) {
        self.last_attempt_at = Some(chrono::Utc::now().timestamp());
        self.error = None;
    }

    pub(crate) fn complete(
        &mut self,
        seen: usize,
        applied: usize,
        conflicts: usize,
        disabled: usize,
    ) {
        self.last_success_at = Some(chrono::Utc::now().timestamp());
        self.seen = seen;
        self.applied = applied;
        self.conflicts = conflicts;
        self.disabled = disabled;
    }
}

pub(crate) fn pause_bulk_absence(managed: usize, missing: usize) -> bool {
    managed >= 20 && missing > managed / 2
}

pub(crate) async fn fetch_ldap_snapshot(
    provider: &dyn AuthProvider,
) -> Result<LdapSnapshot, String> {
    match tokio::time::timeout(
        std::time::Duration::from_secs(120),
        provider.ldap_snapshot(),
    )
    .await
    {
        Ok(Ok(Some(snapshot))) if !snapshot.profiles.is_empty() => {
            let mut seen = std::collections::HashSet::new();
            for profile in &snapshot.profiles {
                let valid = profile.ldap.as_ref().is_some_and(|link| {
                    link.directory == snapshot.directory && seen.insert(link.object_id)
                });
                if !valid {
                    return Err("目录检索返回重复或无效的对象标识".into());
                }
            }
            Ok(snapshot)
        }
        Ok(Ok(_)) => Err("目录检索为空，已保留上一轮人员状态".into()),
        Ok(Err(error)) => {
            tracing::warn!(%error, "LDAP 同步检索失败");
            Err("目录检索失败，请检查连接、绑定权限和搜索范围".into())
        }
        Err(_) => Err("目录检索超时".into()),
    }
}

pub(crate) fn merge_ldap_profile<'a>(
    profile: &UserProfile,
    candidates: impl Iterator<Item = &'a StoredUser> + Clone,
    from_snapshot: bool,
) -> Result<StoredUser, UserStoreError> {
    let link = profile
        .ldap
        .as_ref()
        .ok_or_else(|| UserStoreError::Backend("LDAP identity missing".into()))?;
    let matched = candidates.clone().find(|user| {
        user.ldap.as_ref().is_some_and(|saved| {
            saved.directory == link.directory && saved.object_id == link.object_id
        })
    });
    let legacy = candidates.clone().find(|user| user.id == profile.id);
    let existing = matched.or_else(|| {
        legacy.filter(|user| {
            user.ldap.is_none()
                && user.source == UserSource::Ldap
                && user.username.eq_ignore_ascii_case(&profile.username)
        })
    });
    if candidates.clone().any(|user| {
        user.username.eq_ignore_ascii_case(&profile.username)
            && existing.is_none_or(|current| user.id != current.id)
    }) || (matched.is_none() && legacy.is_some() && existing.is_none())
    {
        return Err(UserStoreError::UsernameTaken(profile.username.clone()));
    }

    let mut user = if let Some(user) = existing {
        user.clone()
    } else {
        let mut user = StoredUser::from_profile(profile);
        user.id = Uuid::new_v4();
        user
    };
    let was_disabled = existing
        .and_then(|user| user.ldap.as_ref())
        .is_some_and(|ldap| ldap.disabled);
    user.username.clone_from(&profile.username);
    user.display_name.clone_from(&profile.display_name);
    user.department.clone_from(&profile.department);
    user.ldap = Some(LdapIdentity {
        disabled: was_disabled,
        ..link.clone()
    });
    if from_snapshot {
        user.ldap_missing_runs = 0;
        user.set_directory_disabled(link.disabled);
    }
    user.updated_at = chrono::Utc::now().timestamp_millis();
    Ok(user)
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

    async fn upsert_ldap(&self, profile: &UserProfile) -> Result<StoredUser, UserStoreError>;

    async fn run_ldap_sync(
        &self,
        provider: &dyn AuthProvider,
        interval_secs: i64,
        force: bool,
    ) -> Result<bool, UserStoreError>;

    async fn ldap_sync_report(&self) -> Result<LdapSyncReport, UserStoreError>;
    async fn flush_ldap_revocations(&self) -> Result<(), UserStoreError>;

    /// 创建本地注册账号（用户名冲突返回 UsernameTaken）
    async fn create_local(&self, user: &StoredUser) -> Result<(), UserStoreError>;

    /// 首次管理员初始化是否已完成。
    async fn admin_bootstrap_complete(&self) -> Result<bool, UserStoreError>;

    /// 原子创建首个管理员：仅当尚未初始化且没有管理员记录时写入。
    /// 返回 `true` = 创建成功；`false` = 已存在管理员，未写入。
    async fn create_first_admin(&self, user: &StoredUser) -> Result<bool, UserStoreError>;

    /// Create a separate local recovery identity when the initialized store has no active local admin.
    async fn create_recovery_admin(&self, user: &StoredUser) -> Result<bool, UserStoreError>;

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

    /// 存储 TOTP 种子（加密落库；用户必须已存在）；新种子默认未确认
    async fn put_totp_secret(&self, id: Uuid, secret: &str) -> Result<(), UserStoreError>;

    /// 确认 TOTP 绑定（用户提交首个有效验证码后置为已确认）
    async fn confirm_totp_secret(&self, id: Uuid) -> Result<(), UserStoreError>;

    /// 查询 TOTP 种子是否已确认绑定
    async fn totp_secret_confirmed(&self, id: Uuid) -> Result<bool, UserStoreError>;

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
    /// 已确认绑定的用户集合
    confirmed: Mutex<HashSet<Uuid>>,
    ldap_sync: tokio::sync::Mutex<()>,
    ldap_revocations: tokio::sync::Mutex<()>,
    ldap_report: Mutex<LdapSyncReport>,
}

impl MemoryUserStore {
    pub fn new(cipher: SeedCipher) -> Self {
        Self {
            cipher,
            users: Mutex::new(HashMap::new()),
            secrets: Mutex::new(HashMap::new()),
            confirmed: Mutex::new(HashSet::new()),
            ldap_sync: tokio::sync::Mutex::new(()),
            ldap_revocations: tokio::sync::Mutex::new(()),
            ldap_report: Mutex::default(),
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

    async fn upsert_ldap(&self, profile: &UserProfile) -> Result<StoredUser, UserStoreError> {
        let mut users = self.users.lock().unwrap();
        let user = merge_ldap_profile(profile, users.values(), false)?;
        users.insert(user.id, user.clone());
        Ok(user)
    }

    async fn run_ldap_sync(
        &self,
        provider: &dyn AuthProvider,
        interval_secs: i64,
        force: bool,
    ) -> Result<bool, UserStoreError> {
        let Ok(_guard) = self.ldap_sync.try_lock() else {
            return Ok(false);
        };
        let mut report = self.ldap_report.lock().unwrap().clone();
        if !force && !report.due(interval_secs, chrono::Utc::now().timestamp()) {
            return Ok(false);
        }
        report.start();
        match fetch_ldap_snapshot(provider).await {
            Ok(snapshot) => {
                let mut users = self.users.lock().unwrap();
                let mut applied = 0;
                let mut disabled = 0;
                let mut seen = std::collections::HashSet::new();
                for profile in &snapshot.profiles {
                    let link = profile.ldap.as_ref().expect("validated snapshot");
                    seen.insert(link.object_id);
                    match merge_ldap_profile(profile, users.values(), true) {
                        Ok(user) => {
                            disabled += usize::from(
                                user.ldap_revoke_pending
                                    && users.get(&user.id).is_none_or(|old| {
                                        !old.ldap.as_ref().is_some_and(|ldap| ldap.disabled)
                                    }),
                            );
                            users.insert(user.id, user);
                            applied += 1;
                        }
                        Err(UserStoreError::UsernameTaken(_)) => {
                            if let Some(user) = users.values_mut().find(|user| {
                                user.ldap.as_ref().is_some_and(|existing| {
                                    existing.directory == link.directory
                                        && existing.object_id == link.object_id
                                })
                            }) {
                                user.ldap_missing_runs = 0;
                                if link.disabled && user.set_directory_disabled(true) {
                                    disabled += 1;
                                }
                            }
                        }
                        Err(e) => return Err(e),
                    }
                }
                let mut managed = 0;
                let mut missing = 0;
                for link in users.values().filter_map(|user| user.ldap.as_ref()) {
                    if link.directory == snapshot.directory && !link.disabled {
                        managed += 1;
                        missing += usize::from(!seen.contains(&link.object_id));
                    }
                }
                report.absence_paused = pause_bulk_absence(managed, missing);
                if !report.absence_paused {
                    for user in users.values_mut() {
                        if user.ldap.as_ref().is_some_and(|link| {
                            link.directory == snapshot.directory && !seen.contains(&link.object_id)
                        }) && user.record_ldap_absence()
                        {
                            disabled += 1;
                        }
                    }
                }
                report.complete(seen.len(), applied, seen.len() - applied, disabled);
            }
            Err(error) => report.error = Some(error),
        }
        report.local_admin_available = Some(
            self.users
                .lock()
                .unwrap()
                .values()
                .any(is_local_administrator),
        );
        *self.ldap_report.lock().unwrap() = report;
        Ok(true)
    }

    async fn ldap_sync_report(&self) -> Result<LdapSyncReport, UserStoreError> {
        Ok(self.ldap_report.lock().unwrap().clone())
    }

    async fn flush_ldap_revocations(&self) -> Result<(), UserStoreError> {
        let Ok(_guard) = self.ldap_revocations.try_lock() else {
            return Ok(());
        };
        let pending: Vec<_> = self
            .users
            .lock()
            .unwrap()
            .values()
            .filter(|user| user.ldap_revoke_pending)
            .map(|user| (user.id, user.ldap_revoked_at))
            .collect();
        for (id, revoked_at) in pending {
            common::session::try_revoke_user_access(id, 12 * 3600)
                .await
                .map_err(|error| UserStoreError::Backend(error.to_string()))?;
            if let Some(user) = self.users.lock().unwrap().get_mut(&id) {
                if user.ldap_revoked_at == revoked_at {
                    user.ldap_revoke_pending = false;
                }
            }
        }
        Ok(())
    }

    async fn create_local(&self, user: &StoredUser) -> Result<(), UserStoreError> {
        let mut users = self.users.lock().unwrap();
        if users.values().any(|u| {
            u.username == user.username
                || (u.ldap.is_some() && u.username.eq_ignore_ascii_case(&user.username))
        }) {
            return Err(UserStoreError::UsernameTaken(user.username.clone()));
        }
        let now = chrono::Utc::now().timestamp_millis();
        let mut e = user.clone();
        e.created_at = now;
        e.updated_at = now;
        users.insert(e.id, e);
        Ok(())
    }

    async fn admin_bootstrap_complete(&self) -> Result<bool, UserStoreError> {
        let users = self.users.lock().unwrap();
        Ok(users.values().any(|u| u.roles.iter().any(|r| r == "admin")))
    }

    async fn create_first_admin(&self, user: &StoredUser) -> Result<bool, UserStoreError> {
        let mut users = self.users.lock().unwrap();
        if users.values().any(|u| u.roles.iter().any(|r| r == "admin")) {
            return Ok(false);
        }
        if users.values().any(|u| {
            u.username == user.username
                || (u.ldap.is_some() && u.username.eq_ignore_ascii_case(&user.username))
        }) {
            return Err(UserStoreError::UsernameTaken(user.username.clone()));
        }
        let now = chrono::Utc::now().timestamp_millis();
        let mut e = user.clone();
        e.created_at = now;
        e.updated_at = now;
        users.insert(e.id, e);
        Ok(true)
    }

    async fn create_recovery_admin(&self, user: &StoredUser) -> Result<bool, UserStoreError> {
        let mut users = self.users.lock().unwrap();
        if !users
            .values()
            .any(|user| user.roles.iter().any(|role| role == "admin"))
            || users.values().any(is_local_administrator)
        {
            return Ok(false);
        }
        if users
            .values()
            .any(|existing| existing.username.eq_ignore_ascii_case(&user.username))
        {
            return Err(UserStoreError::UsernameTaken(user.username.clone()));
        }
        users.insert(user.id, user.clone());
        Ok(true)
    }

    async fn apply_admin_patch(
        &self,
        id: Uuid,
        patch: &AdminUserPatch,
    ) -> Result<Option<StoredUser>, UserStoreError> {
        let mut users = self.users.lock().unwrap();
        if removes_admin_access(patch) {
            if let Some(target) = users.get(&id).filter(|user| is_active_administrator(user)) {
                if !users
                    .values()
                    .any(|user| user.id != id && is_active_administrator(user))
                {
                    return Err(UserStoreError::LastAdministrator);
                }
                if is_local_administrator(target)
                    && !users
                        .values()
                        .any(|user| user.id != id && is_local_administrator(user))
                {
                    return Err(UserStoreError::LastLocalAdministrator);
                }
            }
        }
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
                let now = chrono::Utc::now().timestamp_millis();
                e.password_hash = Some(hash.to_string());
                e.password_changed_at = now;
                e.updated_at = now;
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
        self.confirmed.lock().unwrap().remove(&id);
        Ok(())
    }

    async fn confirm_totp_secret(&self, id: Uuid) -> Result<(), UserStoreError> {
        if !self.secrets.lock().unwrap().contains_key(&id) {
            return Err(UserStoreError::NotFound(id));
        }
        self.confirmed.lock().unwrap().insert(id);
        Ok(())
    }

    async fn totp_secret_confirmed(&self, id: Uuid) -> Result<bool, UserStoreError> {
        Ok(self.confirmed.lock().unwrap().contains(&id))
    }

    async fn delete_totp_secret(&self, id: Uuid) -> Result<(), UserStoreError> {
        if self.secrets.lock().unwrap().remove(&id).is_none() {
            return Err(UserStoreError::NotFound(id));
        }
        self.confirmed.lock().unwrap().remove(&id);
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
pub(crate) mod ldap_tests {
    use super::*;
    use crate::auth::AuthError;

    pub struct Directory {
        pub profiles: Mutex<Option<Vec<UserProfile>>>,
    }

    #[async_trait]
    impl AuthProvider for Directory {
        fn name(&self) -> &str {
            "test_ldap"
        }

        fn supports_ldap_sync(&self) -> bool {
            true
        }

        async fn verify(&self, username: &str, _: &str) -> Result<Option<UserProfile>, AuthError> {
            let profiles = self.profiles.lock().unwrap();
            let profiles = profiles.as_ref().ok_or(AuthError::DirectoryUnavailable)?;
            Ok(profiles
                .iter()
                .find(|profile| profile.username == username)
                .cloned())
        }

        async fn ldap_snapshot(&self) -> Result<Option<LdapSnapshot>, AuthError> {
            let profiles = self
                .profiles
                .lock()
                .unwrap()
                .clone()
                .ok_or(AuthError::DirectoryUnavailable)?;
            let directory = profiles
                .first()
                .and_then(|profile| profile.ldap.as_ref())
                .map(|link| link.directory.clone())
                .unwrap_or_default();
            Ok(Some(LdapSnapshot {
                directory,
                profiles,
            }))
        }
    }

    pub fn person(directory: &str, username: &str) -> UserProfile {
        UserProfile {
            id: Uuid::new_v4(),
            username: username.into(),
            display_name: username.into(),
            department: "Finance".into(),
            roles: vec!["employee".into()],
            ldap: Some(LdapIdentity {
                directory: directory.into(),
                object_id: Uuid::new_v4(),
                disabled: false,
            }),
        }
    }

    pub async fn check_ldap_lifecycle(store: &dyn UserStore) {
        let directory_id = Uuid::new_v4().to_string();
        let mut alice = person(&directory_id, &format!("alice-{directory_id}"));
        let bob = person(&directory_id, &format!("bob-{directory_id}"));
        let carol = person(&directory_id, &format!("carol-{directory_id}"));
        let old_id = alice.id;
        let mut legacy = alice.clone();
        legacy.ldap = None;
        store
            .upsert_profile(&StoredUser::from_profile(&legacy))
            .await
            .unwrap();
        store
            .put_totp_secret(old_id, "JBSWY3DPEHPK3PXP")
            .await
            .unwrap();

        let provider = Directory {
            profiles: Mutex::new(Some(vec![alice.clone(), bob.clone(), carol.clone()])),
        };
        assert!(store.run_ldap_sync(&provider, 900, true).await.unwrap());
        assert!(!store.run_ldap_sync(&provider, 900, false).await.unwrap());
        assert_eq!(store.ldap_sync_report().await.unwrap().seen, 3);
        let bob_user = store.get_by_username(&bob.username).await.unwrap().unwrap();

        alice.id = Uuid::new_v4();
        alice.username = format!("alice-renamed-{directory_id}");
        alice.department = "Engineering".into();
        alice.roles.clear();
        let renamed = store.upsert_ldap(&alice).await.unwrap();
        assert_eq!(renamed.id, old_id);
        assert_eq!(renamed.roles, ["employee"]);
        assert_eq!(renamed.department, "Engineering");
        assert_eq!(
            store.get_totp_secret(old_id).await.unwrap().unwrap(),
            "JBSWY3DPEHPK3PXP"
        );

        let impostor = person(&directory_id, &alice.username);
        assert!(matches!(
            store.upsert_ldap(&impostor).await,
            Err(UserStoreError::UsernameTaken(_))
        ));

        *provider.profiles.lock().unwrap() = Some(vec![alice.clone(), carol.clone()]);
        store.run_ldap_sync(&provider, 900, true).await.unwrap();
        assert_eq!(
            store
                .get_by_id(bob_user.id)
                .await
                .unwrap()
                .unwrap()
                .effective_status(),
            UserStatus::Active
        );

        for unavailable in [None, Some(Vec::new())] {
            *provider.profiles.lock().unwrap() = unavailable;
            store.run_ldap_sync(&provider, 900, true).await.unwrap();
            assert!(store.ldap_sync_report().await.unwrap().error.is_some());
            assert_eq!(
                store
                    .get_by_id(bob_user.id)
                    .await
                    .unwrap()
                    .unwrap()
                    .ldap_missing_runs,
                1
            );
        }

        alice.ldap.as_mut().unwrap().disabled = true;
        *provider.profiles.lock().unwrap() = Some(vec![alice.clone(), carol.clone()]);
        store.run_ldap_sync(&provider, 900, true).await.unwrap();
        assert_eq!(store.ldap_sync_report().await.unwrap().disabled, 2);
        for user_id in [old_id, bob_user.id] {
            let user = store.get_by_id(user_id).await.unwrap().unwrap();
            assert_eq!(user.effective_status(), UserStatus::Disabled);
            assert!(user.ldap_revoke_pending);
        }
        store.flush_ldap_revocations().await.unwrap();

        store
            .apply_admin_patch(
                old_id,
                &AdminUserPatch {
                    status: Some(UserStatus::Disabled),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        alice.ldap.as_mut().unwrap().disabled = false;
        *provider.profiles.lock().unwrap() = Some(vec![alice, bob, carol]);
        store.run_ldap_sync(&provider, 900, true).await.unwrap();
        let alice = store.get_by_id(old_id).await.unwrap().unwrap();
        assert!(!alice.ldap.unwrap().disabled);
        assert_eq!(alice.status, UserStatus::Disabled);
        let bob = store.get_by_id(bob_user.id).await.unwrap().unwrap();
        assert_eq!(bob.effective_status(), UserStatus::Active);
        assert!(bob.ldap_revoked_at > 0);
    }

    pub async fn check_ldap_admin_recovery(store: &dyn UserStore) {
        let directory = "admin-recovery-directory";
        let mut directory_admin = person(directory, "directory-admin");
        let inactive_admin = person(directory, "directory-employee");
        let recovery = |name: &str| {
            let mut user =
                StoredUser::new_local(Uuid::new_v4(), name, name, "", "test-credential".into());
            user.status = UserStatus::Active;
            user.roles = vec!["admin".into()];
            user
        };
        let local = recovery("local-recovery");
        let other = recovery("other-recovery");
        assert!(!store.create_recovery_admin(&local).await.unwrap());
        let provider = Directory {
            profiles: Mutex::new(Some(vec![directory_admin.clone(), inactive_admin.clone()])),
        };
        store.run_ldap_sync(&provider, 900, true).await.unwrap();
        let stored = store
            .get_by_username(&directory_admin.username)
            .await
            .unwrap()
            .unwrap();
        store
            .apply_admin_patch(
                stored.id,
                &AdminUserPatch {
                    roles: Some(vec!["admin".into()]),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .ldap_sync_report()
                .await
                .unwrap()
                .local_admin_available,
            Some(false)
        );

        // Recovery never replaces an existing directory identity.
        assert!(matches!(
            store
                .create_recovery_admin(&recovery("DIRECTORY-ADMIN"))
                .await,
            Err(UserStoreError::UsernameTaken(_))
        ));

        // A real directory revocation is applied even if it temporarily leaves no usable admin.
        directory_admin.ldap.as_mut().unwrap().disabled = true;
        *provider.profiles.lock().unwrap() =
            Some(vec![directory_admin.clone(), inactive_admin.clone()]);
        store.run_ldap_sync(&provider, 900, true).await.unwrap();
        let disabled = store.get_by_id(stored.id).await.unwrap().unwrap();
        assert_eq!(disabled.effective_status(), UserStatus::Disabled);
        assert!(disabled.ldap_revoke_pending);

        let (a, b) = tokio::join!(
            store.create_recovery_admin(&local),
            store.create_recovery_admin(&other)
        );
        let local = if a.unwrap() {
            assert!(!b.unwrap());
            local
        } else {
            assert!(b.unwrap());
            other
        };
        assert!(store.admin_bootstrap_complete().await.unwrap());
        assert_eq!(
            store
                .get_by_id(local.id)
                .await
                .unwrap()
                .unwrap()
                .password_hash,
            local.password_hash
        );

        store.flush_ldap_revocations().await.unwrap();
        directory_admin.ldap.as_mut().unwrap().disabled = false;
        *provider.profiles.lock().unwrap() = Some(vec![directory_admin, inactive_admin]);
        store.run_ldap_sync(&provider, 900, true).await.unwrap();
        assert_eq!(
            store
                .ldap_sync_report()
                .await
                .unwrap()
                .local_admin_available,
            Some(true)
        );
        assert!(matches!(
            store
                .apply_admin_patch(
                    local.id,
                    &AdminUserPatch {
                        roles: Some(vec!["employee".into()]),
                        ..Default::default()
                    }
                )
                .await,
            Err(UserStoreError::LastLocalAdministrator)
        ));
        assert!(store
            .apply_admin_patch(
                stored.id,
                &AdminUserPatch {
                    status: Some(UserStatus::Disabled),
                    ..Default::default()
                }
            )
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn ldap_admin_recovery_memory() {
        check_ldap_admin_recovery(&MemoryUserStore::new(SeedCipher::random())).await;
    }

    #[tokio::test]
    async fn ldap_lifecycle_memory() {
        check_ldap_lifecycle(&MemoryUserStore::new(SeedCipher::random())).await;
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
            ldap: None,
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
            ldap: None,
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
