//! 角色库（RBAC）：角色实体 + 菜单/操作权限授予
//!
//! 模型：用户 → 角色（多对多，角色 id 随 JWT 下发）→ 菜单/操作权限。
//! 员工端可见菜单 = 模块已启用 ∧（用户任一已知角色 all_menus 或 menu_ids 含该模块）；
//! 用户无任何已知角色（未分配 / LDAP 组角色）时回退模块注册表旧语义（无角色限制 = 全员）。
//!
//! 数据来源：`data/roles.json`（首次加载播种内置角色 admin/user）。
//! admin-service 为写入方（角色管理页）；auth-service 只读校验角色分配。

use crate::modules::{ModuleRegistry, ModuleView};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

/// 角色（RBAC 核心实体）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Role {
    /// 唯一标识：用户角色与菜单权限均引用此 id（创建后不可改）
    pub id: String,
    /// 显示名
    pub name: String,
    /// 描述
    #[serde(default)]
    pub description: String,
    /// 内置角色：不可删除（admin/user）
    pub builtin: bool,
    /// true = 可见所有启用菜单（系统管理员专用语义）
    pub all_menus: bool,
    /// 菜单权限：可见模块 id 列表（all_menus=false 时以此为准）
    #[serde(default)]
    pub menu_ids: Vec<String>,
    /// 操作权限（预留：user.manage / mail.send 等；v1 为自由字符串列表）
    #[serde(default)]
    pub permissions: Vec<String>,
}

/// 角色库操作错误
#[derive(Debug, PartialEq)]
pub enum RoleError {
    /// id 非法（空 / 超长 / 含空白或非法字符）
    InvalidId(String),
    /// 名称非法
    InvalidName(String),
    /// 内置角色受保护（不可删除；admin 的 all_menus 不可关）
    BuiltinProtected(String),
    /// 目标不存在
    NotFound,
    /// 其他副本已修改角色库（乐观锁冲突，重载后重试）
    Conflict(String),
}

impl std::fmt::Display for RoleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RoleError::InvalidId(m) => write!(f, "角色标识非法：{m}"),
            RoleError::InvalidName(m) => write!(f, "角色名称非法：{m}"),
            RoleError::BuiltinProtected(m) => write!(f, "内置角色受保护：{m}"),
            RoleError::NotFound => write!(f, "角色不存在"),
            RoleError::Conflict(m) => write!(f, "{m}"),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// id 校验：非空、≤32、仅 [A-Za-z0-9_-]（随 JWT 下发，禁止空白/中文/特殊字符）
fn valid_id(id: &str) -> Result<(), RoleError> {
    if id.is_empty() || id.chars().count() > 32 {
        return Err(RoleError::InvalidId("不能为空且不超过 32 字符".into()));
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(RoleError::InvalidId(
            "仅允许字母、数字、下划线和连字符".into(),
        ));
    }
    Ok(())
}

fn clean_list(v: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in v {
        let t = s.trim();
        if !t.is_empty() && !out.iter().any(|x| x == t) {
            out.push(t.to_string());
        }
    }
    out.sort();
    out
}

/// 内置角色播种：admin（全菜单）+ user（播种时的全部模块）
fn seed_roles(module_ids: &[String]) -> Vec<Role> {
    vec![
        Role {
            id: "admin".into(),
            name: "系统管理员".into(),
            description: "全部菜单与操作权限（内置，不可删除）".into(),
            builtin: true,
            all_menus: true,
            menu_ids: Vec::new(),
            permissions: vec!["*".into()],
        },
        Role {
            id: "user".into(),
            name: "普通员工".into(),
            description: "基础员工菜单（内置，不可删除；可按需调整菜单权限）".into(),
            builtin: true,
            all_menus: false,
            menu_ids: module_ids.to_vec(),
            permissions: Vec::new(),
        },
    ]
}

/// 角色库存储（JSON 文件，毒锁容忍）
///
/// 多副本部署（审计 A-05）：读取前按 mtime 热加载；写入原子写 + mtime 乐观锁。
pub struct RoleStore {
    path: PathBuf,
    data: Mutex<Vec<Role>>,
    mtime: Mutex<Option<SystemTime>>,
}

impl RoleStore {
    /// 加载；文件缺失/为空时按 known_module_ids 播种内置角色并持久化
    pub fn load(path: impl Into<PathBuf>, known_module_ids: &[String]) -> Self {
        let path = path.into();
        let data: Vec<Role> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .filter(|v: &Vec<Role>| !v.is_empty())
            .unwrap_or_else(|| seed_roles(known_module_ids));
        let store = Self {
            path: path.clone(),
            data: Mutex::new(data),
            mtime: Mutex::new(None),
        };
        // 播种或文件损坏时落盘一次
        if !path.exists() {
            let _ = store.persist();
        }
        *lock(&store.mtime) = store.file_mtime();
        store
    }

    /// 全部角色（内置优先，其次按 id）
    pub fn list(&self) -> Vec<Role> {
        self.reload_if_changed();
        let mut v = lock(&self.data).clone();
        v.sort_by(|a, b| b.builtin.cmp(&a.builtin).then_with(|| a.id.cmp(&b.id)));
        v
    }

    pub fn get(&self, id: &str) -> Option<Role> {
        self.reload_if_changed();
        lock(&self.data).iter().find(|r| r.id == id).cloned()
    }

    /// 创建或更新（按 id）。内置角色保护：builtin 标志与 admin 的 all_menus 不可被修改。
    pub fn upsert(&self, role: Role) -> Result<Role, RoleError> {
        valid_id(&role.id)?;
        if role.name.trim().is_empty() || role.name.chars().count() > 32 {
            return Err(RoleError::InvalidName("不能为空且不超过 32 字符".into()));
        }
        let mut role = role;
        role.id = role.id.trim().to_string();
        role.name = role.name.trim().to_string();
        role.description = role.description.trim().to_string();
        role.menu_ids = clean_list(&role.menu_ids);
        role.permissions = clean_list(&role.permissions);

        self.reload_if_changed();
        let expected = *lock(&self.mtime);
        let mut data = lock(&self.data);
        match data.iter_mut().find(|r| r.id == role.id) {
            Some(existing) => {
                // 内置角色：保留保护字段
                role.builtin = existing.builtin;
                if existing.id == "admin" {
                    role.all_menus = true;
                }
                *existing = role.clone();
            }
            None => {
                // 新建：id 撞内置已存在的情况不会发生（上面已匹配）；新建角色不可自称内置
                role.builtin = false;
                data.push(role.clone());
            }
        }
        drop(data);
        self.persist_checked(expected)?;
        Ok(role)
    }

    /// 删除；内置角色拒绝
    pub fn remove(&self, id: &str) -> Result<bool, RoleError> {
        self.reload_if_changed();
        let expected = *lock(&self.mtime);
        let mut data = lock(&self.data);
        let pos = data
            .iter()
            .position(|r| r.id == id)
            .ok_or(RoleError::NotFound)?;
        if data[pos].builtin {
            return Err(RoleError::BuiltinProtected(id.into()));
        }
        data.remove(pos);
        drop(data);
        self.persist_checked(expected)?;
        Ok(true)
    }

    fn file_mtime(&self) -> Option<SystemTime> {
        std::fs::metadata(&self.path)
            .ok()
            .and_then(|m| m.modified().ok())
    }

    fn reload_if_changed(&self) {
        let Some(mtime) = self.file_mtime() else {
            return;
        };
        if *lock(&self.mtime) == Some(mtime) {
            return;
        }
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return;
        };
        if let Ok(list) = serde_json::from_str::<Vec<Role>>(&text) {
            if !list.is_empty() {
                *lock(&self.data) = list;
                *lock(&self.mtime) = Some(mtime);
                tracing::debug!(path = %self.path.display(), "角色库已热加载");
            }
        }
    }

    fn persist_checked(&self, expected: Option<SystemTime>) -> Result<(), RoleError> {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let text = {
            let data = lock(&self.data);
            serde_json::to_string_pretty(&*data).map_err(|e| RoleError::InvalidId(e.to_string()))?
        };
        match crate::fsutil::write_if_unchanged(&self.path, text.as_bytes(), expected) {
            Ok(true) => {
                *lock(&self.mtime) = self.file_mtime();
                Ok(())
            }
            Ok(false) => {
                *lock(&self.mtime) = None;
                self.reload_if_changed();
                Err(RoleError::Conflict(
                    "角色库已被其他副本修改，请刷新后重试".into(),
                ))
            }
            Err(e) => Err(RoleError::InvalidId(e.to_string())),
        }
    }

    fn persist(&self) -> Result<(), RoleError> {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let data = lock(&self.data);
        let json = serde_json::to_string_pretty(&*data)
            .map_err(|e| RoleError::InvalidId(e.to_string()))?;
        crate::fsutil::write_private(&self.path, json.as_bytes())
            .map_err(|e| RoleError::InvalidId(e.to_string()))?;
        drop(data);
        *lock(&self.mtime) = self.file_mtime();
        Ok(())
    }
}

/// 员工端生效菜单（RBAC 过滤）：
/// - 用户有已知角色：模块 enabled ∧（任一角色 all_menus ∨ menu_ids 含模块 id）
/// - 用户无任何已知角色（未分配/LDAP 组角色）：回退模块注册表旧语义（无角色限制 = 全员）
pub fn effective_modules(
    registry: &ModuleRegistry,
    store: &RoleStore,
    user_roles: &[String],
) -> Vec<ModuleView> {
    let roles = store.list();
    let known: Vec<&Role> = roles
        .iter()
        .filter(|r| user_roles.iter().any(|ur| ur == &r.id))
        .collect();
    if known.is_empty() {
        return registry.visible_to(user_roles);
    }
    registry
        .all()
        .into_iter()
        .filter(|m| {
            m.enabled
                && known
                    .iter()
                    .any(|r| r.all_menus || r.menu_ids.iter().any(|id| id == &m.id))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir {
        path: PathBuf,
    }
    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("eim-roles-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            TempDir { path }
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    const MODULES: &[&str] = &["chat", "contacts", "ai", "files", "mail"];

    fn module_ids() -> Vec<String> {
        MODULES.iter().map(|s| s.to_string()).collect()
    }

    fn ids(v: &[String]) -> Vec<String> {
        v.to_vec()
    }

    #[test]
    fn seed_and_persist() {
        let dir = TempDir::new();
        let path = dir.path.join("roles.json");
        let store = RoleStore::load(&path, &module_ids());
        let list = store.list();
        assert_eq!(list.len(), 2);
        // 内置优先 + id 排序：admin 在前
        assert_eq!(list[0].id, "admin");
        assert!(list[0].all_menus && list[0].builtin);
        assert_eq!(list[1].id, "user");
        assert_eq!(ids(&list[1].menu_ids), module_ids());
        // 已落盘
        assert!(path.exists());
        // 重启存活
        let store2 = RoleStore::load(&path, &module_ids());
        assert_eq!(store2.list(), list);
    }

    /// 多副本：角色保存后其他副本读取一致；后写者不覆盖先写者（审计 A-05）
    #[test]
    fn replica_writes_stay_consistent() {
        let path = TempDir::new().path.join("roles.json");
        let ids = module_ids();
        let a = RoleStore::load(&path, &ids);
        let b = RoleStore::load(&path, &ids);

        a.upsert(Role {
            id: "hr".into(),
            name: "人事".into(),
            description: String::new(),
            builtin: false,
            all_menus: false,
            menu_ids: vec!["chat".into()],
            permissions: vec![],
        })
        .unwrap();
        assert!(b.get("hr").is_some(), "B 副本应热加载 A 写入的角色");

        // B 的写基于热加载后的最新状态，A 的角色不会丢失
        b.upsert(Role {
            id: "fin".into(),
            name: "财务".into(),
            description: String::new(),
            builtin: false,
            all_menus: false,
            menu_ids: vec!["mail".into()],
            permissions: vec![],
        })
        .unwrap();

        let latest = RoleStore::load(&path, &ids);
        assert!(latest.get("hr").is_some(), "A 的角色不应被覆盖");
        assert!(latest.get("fin").is_some(), "B 的角色应保留");
    }

    #[test]
    fn upsert_custom_and_builtin_protection() {
        let dir = TempDir::new();
        let store = RoleStore::load(dir.path.join("roles.json"), &module_ids());

        // 新建自定义角色
        store
            .upsert(Role {
                id: "hr".into(),
                name: " 人事 ".into(),
                description: String::new(),
                builtin: false,
                all_menus: false,
                menu_ids: vec!["chat".into(), "chat".into(), " mail ".into(), "".into()],
                permissions: vec![],
            })
            .unwrap();
        let hr = store.get("hr").unwrap();
        assert_eq!(hr.name, "人事"); // trim
        assert_eq!(hr.menu_ids, vec!["chat".to_string(), "mail".to_string()]); // 去重 trim 排序
        assert!(!hr.builtin); // 新建不可自称内置

        // 内置角色：不可删除；admin all_menus 不可关
        assert_eq!(
            store.remove("admin"),
            Err(RoleError::BuiltinProtected("admin".into()))
        );
        store
            .upsert(Role {
                id: "admin".into(),
                name: "管理员".into(),
                description: String::new(),
                builtin: false,   // 试图降级
                all_menus: false, // 试图关全菜单
                menu_ids: vec![],
                permissions: vec![],
            })
            .unwrap();
        let admin = store.get("admin").unwrap();
        assert!(admin.builtin && admin.all_menus);
        assert_eq!(admin.name, "管理员"); // 展示字段可改

        // 自定义角色可删
        assert!(store.remove("hr").unwrap());
        assert_eq!(store.remove("hr"), Err(RoleError::NotFound));
    }

    #[test]
    fn id_and_name_validation() {
        let dir = TempDir::new();
        let store = RoleStore::load(dir.path.join("roles.json"), &module_ids());
        let mk = |id: &str, name: &str| Role {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            builtin: false,
            all_menus: false,
            menu_ids: vec![],
            permissions: vec![],
        };
        assert!(matches!(
            store.upsert(mk("", "x")),
            Err(RoleError::InvalidId(_))
        ));
        assert!(matches!(
            store.upsert(mk("a b", "x")),
            Err(RoleError::InvalidId(_))
        ));
        assert!(matches!(
            store.upsert(mk("中文", "x")),
            Err(RoleError::InvalidId(_))
        ));
        assert!(matches!(
            store.upsert(mk("ok_id-1", "  ")),
            Err(RoleError::InvalidName(_))
        ));
    }
}
