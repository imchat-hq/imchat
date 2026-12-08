//! 模块（菜单）注册表：服务端驱动的功能开关 / 导航清单 / 菜单管理
//!
//! 背景：前端导航栏不再硬编码模块列表，而是按服务端下发渲染——
//! 未开发的模块（enabled=false）前端完全不显示；开发完成后在服务端
//! 打开开关即可，前端无需重新发版。
//!
//! 归属：admin-service（管理面）持有注册表与运行时开关；员工端导航
//! 清单经网关代理到 admin-service，不可用时员工端回退本地注册表。
//!
//! 数据来源（当前实现：菜单数据化，管理端可增删改/排序）：
//! - 菜单清单持久化于 `data/modules.json`（唯一事实源，数组顺序 = 导航顺序）
//! - 首次启动（文件缺失/损坏）时以 `config/modules.toml`（或内置默认）为种子，
//!   并把旧版 `data/modules-overrides.json` 的开关/角色覆盖迁移进来后落盘
//! - 管理端 CRUD（创建/编辑/删除/排序/开关）直接写 `data/modules.json`，跨重启存活

use crate::config::{ModuleDef, ModulesSettings};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

/// 模块视图（API 下发格式）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleView {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub route: String,
    pub enabled: bool,
    pub ready: bool,
    pub description: String,
    /// 可见角色分组（空 = 全员可见）
    pub roles: Vec<String>,
}

impl From<&ModuleDef> for ModuleView {
    fn from(m: &ModuleDef) -> Self {
        Self {
            id: m.id.clone(),
            label: m.label.clone(),
            icon: m.icon.clone(),
            route: m.route.clone(),
            enabled: m.enabled,
            ready: m.ready,
            description: m.description.clone(),
            roles: m.roles.clone(),
        }
    }
}

/// 菜单部分更新补丁（管理端编辑；None = 不修改）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModulePatch {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub route: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub ready: Option<bool>,
    #[serde(default)]
    pub roles: Option<Vec<String>>,
}

/// 菜单存储错误（管理端 API 按类型映射 HTTP 状态）
#[derive(Debug, thiserror::Error)]
pub enum ModuleStoreError {
    #[error("菜单ID不合法：需 1~32 位字母/数字/_/-（收到「{0}」）")]
    InvalidId(String),
    #[error("菜单ID已存在：{0}")]
    DuplicateId(String),
    #[error("菜单名称不合法：不能为空且不超过 16 字")]
    InvalidLabel,
    #[error("菜单路由不合法：需以 / 开头，仅限字母/数字/_/- 且不超过 64 字符（收到「{0}」）")]
    InvalidRoute(String),
    #[error("路由已被其他菜单占用：{0}")]
    DuplicateRoute(String),
    #[error("菜单不存在：{0}")]
    NotFound(String),
    #[error("排序列表与现有菜单不一致（须为全量 id 的一个排列）")]
    BadOrder,
    #[error("菜单持久化失败：{0}")]
    Io(String),
    #[error("菜单清单已被其他副本修改，请刷新后重试：{0}")]
    Conflict(String),
}

/// 旧版运行时覆盖项（仅用于首启迁移；迁移后 modules.json 为唯一事实源）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleOverride {
    pub enabled: bool,
    /// None = 沿用 TOML 默认；Some(list) = 管理端设置（空列表 = 全员可见）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roles: Option<Vec<String>>,
}

/// 菜单注册表：data/modules.json 持久化清单（数组顺序 = 导航顺序）
///
/// 多副本部署（审计 A-05）：读取前按 mtime 热加载其他副本的写入；
/// 写入使用原子写 + mtime 乐观锁，冲突时返回 `Conflict`，避免静默覆盖。
#[derive(Debug)]
pub struct ModuleRegistry {
    base: Mutex<Vec<ModuleDef>>,
    data_path: PathBuf,
    mtime: Mutex<Option<SystemTime>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ==================== 校验 ====================

/// 菜单 id：1~32 位字母/数字/_/-（与角色 id 规则一致，JWT/路由安全）
fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.chars().count() <= 32
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// 菜单路由：以 / 开头（非根路径），仅限字母/数字/_/-
fn valid_route(s: &str) -> bool {
    s.starts_with('/')
        && s != "/"
        && !s.ends_with('/')
        && s.chars().count() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '/' || c == '_' || c == '-')
}

/// 菜单名称：trim 后非空且 ≤16 字
fn clean_label(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() || t.chars().count() > 16 {
        None
    } else {
        Some(t.to_string())
    }
}

/// 角色名清洗：去空白、去空串（避免垃圾数据）
fn clean_roles(rs: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = rs
        .into_iter()
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

impl ModuleRegistry {
    /// 加载菜单清单：
    /// - `data_path`：持久化文件（存在且可解析 → 以其为准）
    /// - `seed`：默认种子（config/modules.toml 解析结果或内置默认）
    /// - `legacy_overrides`：旧版 overrides 文件路径（仅首启迁移用，Some 时读取）
    pub fn load(
        data_path: impl Into<PathBuf>,
        seed: Vec<ModuleDef>,
        legacy_overrides: Option<PathBuf>,
    ) -> Self {
        let data_path = data_path.into();
        let (mut base, need_persist) = match std::fs::read_to_string(&data_path) {
            Ok(text) => match serde_json::from_str::<Vec<ModuleDef>>(&text) {
                Ok(list) if !list.is_empty() => (list, false),
                Ok(_) => {
                    tracing::warn!(path = %data_path.display(), "菜单文件为空，使用默认种子");
                    (seed, true)
                }
                Err(e) => {
                    tracing::warn!(err = %e, path = %data_path.display(), "菜单文件损坏，使用默认种子");
                    (seed, true)
                }
            },
            Err(_) => (seed, true),
        };

        // 首启迁移：把旧版 overrides 的开关/角色覆盖应用到种子清单
        if need_persist {
            if let Some(p) = &legacy_overrides {
                let overrides = load_overrides(p);
                if !overrides.is_empty() {
                    for m in base.iter_mut() {
                        if let Some(o) = overrides.get(&m.id) {
                            m.enabled = o.enabled;
                            if let Some(roles) = &o.roles {
                                m.roles = clean_roles(roles.clone());
                            }
                        }
                    }
                    tracing::info!(
                        count = overrides.len(),
                        path = %p.display(),
                        "旧版模块 overrides 已迁移至菜单清单"
                    );
                }
            }
        }

        let r = Self {
            base: Mutex::new(base),
            data_path,
            mtime: Mutex::new(None),
        };
        if need_persist {
            if let Err(e) = r.persist() {
                tracing::warn!(err = %e, "菜单清单初始持久化失败（不影响启动）");
            }
        }
        // 记录 mtime 基线（后续热加载/乐观锁比对用）
        *lock(&r.mtime) = r.file_mtime();
        r
    }

    /// 从 TOML 配置构建（兼容旧调用方；等价于 load + 默认种子 + 无迁移文件）
    pub fn new(settings: &ModulesSettings, data_path: impl Into<PathBuf>) -> Self {
        Self::load(data_path, settings.modules.clone(), None)
    }

    /// 全部菜单（含停用；管理端展示用，保持存储顺序）
    pub fn all(&self) -> Vec<ModuleView> {
        self.reload_if_changed();
        lock(&self.base).iter().map(ModuleView::from).collect()
    }

    /// 仅启用菜单
    pub fn enabled(&self) -> Vec<ModuleView> {
        self.all().into_iter().filter(|m| m.enabled).collect()
    }

    /// 按用户角色过滤的可见菜单（员工端导航数据源）：
    /// enabled 且（roles 为空 = 全员，或与用户角色有交集）
    pub fn visible_to(&self, user_roles: &[String]) -> Vec<ModuleView> {
        self.all()
            .into_iter()
            .filter(|m| m.enabled)
            .filter(|m| {
                m.roles.is_empty() || m.roles.iter().any(|r| user_roles.iter().any(|ur| ur == r))
            })
            .collect()
    }

    /// 设置菜单开关（管理端）
    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<bool, ModuleStoreError> {
        self.set_module(id, Some(enabled), None)
    }

    /// 设置菜单开关与/或角色分组（部分更新语义）：
    /// - `enabled`: None = 不变
    /// - `roles`: None = 沿用现值；Some(list) = 替换（空列表 = 全员可见）
    pub fn set_module(
        &self,
        id: &str,
        enabled: Option<bool>,
        roles: Option<Vec<String>>,
    ) -> Result<bool, ModuleStoreError> {
        self.reload_if_changed();
        let expected = *lock(&self.mtime);
        let mut base = lock(&self.base);
        let Some(m) = base.iter_mut().find(|m| m.id == id) else {
            return Ok(false);
        };
        if let Some(e) = enabled {
            m.enabled = e;
        }
        if let Some(rs) = roles {
            m.roles = clean_roles(rs);
        }
        drop(base);
        self.persist_checked(expected)?;
        Ok(true)
    }

    /// 新增菜单（管理端）：id/路由唯一，label 非空 ≤16 字
    pub fn create(&self, mut def: ModuleDef) -> Result<(), ModuleStoreError> {
        def.id = def.id.trim().to_string();
        def.label = clean_label(&def.label).ok_or(ModuleStoreError::InvalidLabel)?;
        def.route = def.route.trim().to_string();
        if !valid_id(&def.id) {
            return Err(ModuleStoreError::InvalidId(def.id));
        }
        if !valid_route(&def.route) {
            return Err(ModuleStoreError::InvalidRoute(def.route));
        }
        def.roles = clean_roles(std::mem::take(&mut def.roles));
        self.reload_if_changed();
        let expected = *lock(&self.mtime);
        {
            let base = lock(&self.base);
            if base.iter().any(|m| m.id == def.id) {
                return Err(ModuleStoreError::DuplicateId(def.id));
            }
            if base.iter().any(|m| m.route == def.route) {
                return Err(ModuleStoreError::DuplicateRoute(def.route));
            }
        }
        lock(&self.base).push(def);
        self.persist_checked(expected)
    }

    /// 编辑菜单（部分更新；id 不可改）
    pub fn update(&self, id: &str, patch: ModulePatch) -> Result<(), ModuleStoreError> {
        self.reload_if_changed();
        let expected = *lock(&self.mtime);
        let mut base = lock(&self.base);
        let Some(idx) = base.iter().position(|m| m.id == id) else {
            return Err(ModuleStoreError::NotFound(id.to_string()));
        };
        // 先校验后写入（避免可变借用冲突）
        let label = match &patch.label {
            Some(l) => Some(clean_label(l).ok_or(ModuleStoreError::InvalidLabel)?),
            None => None,
        };
        let route = match &patch.route {
            Some(r) => {
                let r = r.trim().to_string();
                if !valid_route(&r) {
                    return Err(ModuleStoreError::InvalidRoute(r));
                }
                if base
                    .iter()
                    .enumerate()
                    .any(|(i, x)| x.route == r && i != idx)
                {
                    return Err(ModuleStoreError::DuplicateRoute(r));
                }
                Some(r)
            }
            None => None,
        };
        let m = &mut base[idx];
        if let Some(l) = label {
            m.label = l;
        }
        if let Some(r) = route {
            m.route = r;
        }
        if let Some(icon) = patch.icon {
            m.icon = icon.trim().chars().take(16).collect();
        }
        if let Some(desc) = patch.description {
            m.description = desc.trim().chars().take(120).collect();
        }
        if let Some(e) = patch.enabled {
            m.enabled = e;
        }
        if let Some(r) = patch.ready {
            m.ready = r;
        }
        if let Some(rs) = patch.roles {
            m.roles = clean_roles(rs);
        }
        drop(base);
        self.persist_checked(expected)
    }

    /// 删除菜单（角色 menu_ids 中的残留引用由调用方清理）
    pub fn remove(&self, id: &str) -> Result<(), ModuleStoreError> {
        self.reload_if_changed();
        let expected = *lock(&self.mtime);
        let mut base = lock(&self.base);
        let Some(pos) = base.iter().position(|m| m.id == id) else {
            return Err(ModuleStoreError::NotFound(id.to_string()));
        };
        base.remove(pos);
        drop(base);
        self.persist_checked(expected)
    }

    /// 调整导航顺序：ids 须为现有菜单 id 的全量排列
    pub fn reorder(&self, ids: Vec<String>) -> Result<(), ModuleStoreError> {
        self.reload_if_changed();
        let expected = *lock(&self.mtime);
        let mut base = lock(&self.base);
        if ids.len() != base.len() {
            return Err(ModuleStoreError::BadOrder);
        }
        let mut seen = std::collections::HashSet::new();
        for id in &ids {
            if !base.iter().any(|m| &m.id == id) || !seen.insert(id.clone()) {
                return Err(ModuleStoreError::BadOrder);
            }
        }
        let mut by_id: std::collections::HashMap<String, ModuleDef> =
            base.iter().cloned().map(|m| (m.id.clone(), m)).collect();
        *base = ids
            .into_iter()
            .map(|id| by_id.remove(&id).unwrap())
            .collect();
        drop(base);
        self.persist_checked(expected)
    }

    fn file_mtime(&self) -> Option<SystemTime> {
        std::fs::metadata(&self.data_path)
            .ok()
            .and_then(|m| m.modified().ok())
    }

    /// 文件被其他副本更新时重新加载内存副本（同一进程内的写入会先同步 mtime 基线）
    fn reload_if_changed(&self) {
        let Some(mtime) = self.file_mtime() else {
            return;
        };
        if *lock(&self.mtime) == Some(mtime) {
            return;
        }
        self.reload_from_disk(Some(mtime));
    }

    fn reload_from_disk(&self, mtime: Option<SystemTime>) {
        let Ok(text) = std::fs::read_to_string(&self.data_path) else {
            return;
        };
        match serde_json::from_str::<Vec<ModuleDef>>(&text) {
            Ok(list) if !list.is_empty() => {
                *lock(&self.base) = list;
                *lock(&self.mtime) = mtime.or_else(|| self.file_mtime());
                tracing::debug!(path = %self.data_path.display(), "菜单清单已热加载");
            }
            _ => tracing::warn!(
                path = %self.data_path.display(),
                "菜单清单热加载失败（文件损坏/为空），保留内存副本"
            ),
        }
    }

    /// 乐观锁写入：文件 mtime 与读取基线不一致时判定为其他副本已修改，
    /// 丢弃本次内存变更并重载磁盘版本，返回 `Conflict` 让调用方重试。
    fn persist_checked(&self, expected: Option<SystemTime>) -> Result<(), ModuleStoreError> {
        if let Some(parent) = self.data_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ModuleStoreError::Io(e.to_string()))?;
        }
        let text = {
            let base = lock(&self.base);
            serde_json::to_string_pretty(&*base).map_err(|e| ModuleStoreError::Io(e.to_string()))?
        };
        match crate::fsutil::write_if_unchanged(&self.data_path, text.as_bytes(), expected) {
            Ok(true) => {
                *lock(&self.mtime) = self.file_mtime();
                tracing::debug!(path = %self.data_path.display(), "菜单清单已持久化");
                Ok(())
            }
            Ok(false) => {
                self.reload_from_disk(self.file_mtime());
                Err(ModuleStoreError::Conflict(
                    "菜单清单已被其他副本修改，请刷新后重试".into(),
                ))
            }
            Err(e) => Err(ModuleStoreError::Io(e.to_string())),
        }
    }

    /// 初始化落盘（无并发基线，不做冲突检测）
    fn persist(&self) -> Result<(), ModuleStoreError> {
        if let Some(parent) = self.data_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ModuleStoreError::Io(e.to_string()))?;
        }
        let base = lock(&self.base);
        let text = serde_json::to_string_pretty(&*base)
            .map_err(|e| ModuleStoreError::Io(e.to_string()))?;
        crate::fsutil::write_private(&self.data_path, text.as_bytes())
            .map_err(|e| ModuleStoreError::Io(e.to_string()))?;
        drop(base);
        *lock(&self.mtime) = self.file_mtime();
        tracing::debug!(path = %self.data_path.display(), "菜单清单已持久化");
        Ok(())
    }
}

/// 加载旧版 overrides 文件（仅首启迁移用）；兼容两种格式：
/// - v1（旧）：`{"meetings": true}`（纯布尔）
/// - v2：`{"meetings": {"enabled": true, "roles": ["admin"]}}`
///
/// 损坏/无法识别的条目静默跳过（不阻断启动）
fn load_overrides(path: &Path) -> std::collections::HashMap<String, ModuleOverride> {
    let mut out = std::collections::HashMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    let Ok(raw) = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&text) else {
        tracing::warn!(path = %path.display(), "模块 overrides 文件损坏，已忽略");
        return out;
    };
    for (id, value) in raw {
        // v1：布尔
        if let Some(b) = value.as_bool() {
            out.insert(
                id,
                ModuleOverride {
                    enabled: b,
                    roles: None,
                },
            );
            continue;
        }
        // v2：对象
        if let Ok(o) = serde_json::from_value::<ModuleOverride>(value) {
            out.insert(id, o);
        } else {
            tracing::warn!(id = %id, "模块 override 条目格式无法识别，已跳过");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_modules;

    /// 测试临时目录（std temp + Drop 清理）
    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            // 并行测试下 SystemTime 分辨率可能不足，追加自增序号避免目录碰撞
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "eim-common-modules-{}-{:?}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn data_file(dir: &TempDir) -> PathBuf {
        dir.path().join("modules.json")
    }

    fn registry(dir: &TempDir) -> ModuleRegistry {
        ModuleRegistry::load(
            data_file(dir),
            default_modules(),
            Some(dir.path().join("overrides.json")),
        )
    }

    fn def(id: &str, label: &str, route: &str) -> ModuleDef {
        ModuleDef {
            id: id.into(),
            label: label.into(),
            icon: "file".into(),
            route: route.into(),
            enabled: true,
            ready: false,
            description: String::new(),
            roles: vec![],
        }
    }

    #[test]
    fn default_list_matches_config() {
        let dir = TempDir::new();
        let r = registry(&dir);
        let all = r.all();
        assert_eq!(all.len(), default_modules().len());
        // 已开发模块默认启用，占位模块默认停用
        assert!(all.iter().any(|m| m.id == "chat" && m.enabled));
        assert!(all.iter().any(|m| m.id == "toolbox" && !m.enabled));
        let enabled = r.enabled();
        assert!(enabled.iter().all(|m| m.enabled));
        assert!(enabled.len() < all.len());
        // 首启即落盘
        assert!(data_file(&dir).exists());
    }

    #[test]
    fn toggle_persists_and_survives_reload() {
        let dir = TempDir::new();
        let r = registry(&dir);
        assert!(r.set_enabled("meetings", true).unwrap());
        assert!(r.enabled().iter().any(|m| m.id == "meetings"));

        // 重新加载：开关存活
        let r2 = registry(&dir);
        assert!(r2.enabled().iter().any(|m| m.id == "meetings"));

        // 再关掉
        assert!(r2.set_enabled("meetings", false).unwrap());
        let r3 = registry(&dir);
        assert!(!r3.enabled().iter().any(|m| m.id == "meetings"));
    }

    #[test]
    fn unknown_id_rejected() {
        let dir = TempDir::new();
        let r = registry(&dir);
        assert!(!r.set_enabled("no-such-module", true).unwrap());
        assert!(matches!(
            r.update("no-such-module", ModulePatch::default()),
            Err(ModuleStoreError::NotFound(_))
        ));
        assert!(matches!(
            r.remove("no-such-module"),
            Err(ModuleStoreError::NotFound(_))
        ));
    }

    /// 多副本：A 写入后 B 读取应热加载到同一清单（审计 A-05）
    #[test]
    fn replica_reads_other_replica_writes() {
        let dir = TempDir::new();
        let a = registry(&dir);
        let b = registry(&dir);
        a.set_enabled("meetings", true).unwrap();
        assert!(
            b.all().iter().any(|m| m.id == "meetings" && m.enabled),
            "B 副本应热加载 A 的开关变更"
        );
        b.set_enabled("meetings", false).unwrap();
        assert!(
            !a.all().iter().any(|m| m.id == "meetings" && m.enabled),
            "A 副本应热加载 B 的开关变更"
        );
    }

    /// 多副本：两个副本依次保存不同配置，后写者不得覆盖先写者的变更
    #[test]
    fn sequential_replica_writes_keep_both_changes() {
        let dir = TempDir::new();
        let a = registry(&dir);
        let b = registry(&dir);
        a.set_module("ai", None, Some(vec!["admin".into()]))
            .unwrap();
        // B 内存副本早于 A 的写入；保存前应重载，避免用陈旧状态覆盖
        b.set_enabled("meetings", true).unwrap();

        let latest = registry(&dir);
        let ai = latest.all().into_iter().find(|m| m.id == "ai").unwrap();
        assert_eq!(ai.roles, vec!["admin".to_string()], "A 的角色变更不应丢失");
        assert!(
            latest.all().iter().any(|m| m.id == "meetings" && m.enabled),
            "B 的开关变更应保留"
        );
    }

    #[test]
    fn corrupt_data_file_falls_back_to_seed() {
        let dir = TempDir::new();
        std::fs::write(data_file(&dir), "not json{{").unwrap();
        let r = registry(&dir);
        // 损坏数据被忽略，默认种子生效并重新落盘
        assert_eq!(r.all().len(), default_modules().len());
        let text = std::fs::read_to_string(data_file(&dir)).unwrap();
        assert!(serde_json::from_str::<Vec<ModuleDef>>(&text).is_ok());
    }

    #[test]
    fn legacy_overrides_migrated_on_first_seed() {
        let dir = TempDir::new();
        // v1 旧格式：纯布尔
        std::fs::write(dir.path().join("overrides.json"), r#"{"meetings": true}"#).unwrap();
        let r = registry(&dir);
        assert!(r.all().iter().any(|m| m.id == "meetings" && m.enabled));
        // 迁移结果已写入 modules.json；二次加载不再依赖 overrides
        let r2 = registry(&dir);
        assert!(r2.enabled().iter().any(|m| m.id == "meetings"));
    }

    #[test]
    fn role_visibility_filtering() {
        let dir = TempDir::new();
        let r = registry(&dir);
        // 默认清单 roles 全空 → 任何角色都看到全部启用模块
        let everyone = r.visible_to(&[]);
        assert_eq!(everyone.len(), r.enabled().len());

        // 给 meetings 设置角色分组 ["admin"]
        assert!(r
            .set_module("meetings", Some(true), Some(vec!["admin".into()]))
            .unwrap());
        let admin_view = r.visible_to(&["admin".into()]);
        assert!(
            admin_view.iter().any(|m| m.id == "meetings"),
            "admin 应可见"
        );
        let user_view = r.visible_to(&[]);
        assert!(
            !user_view.iter().any(|m| m.id == "meetings"),
            "无角色用户不应可见"
        );
        let other_view = r.visible_to(&["hr".into()]);
        assert!(
            !other_view.iter().any(|m| m.id == "meetings"),
            "hr 不应可见"
        );

        // 清空 roles（Some(空)）→ 恢复全员可见
        assert!(r.set_module("meetings", None, Some(vec![])).unwrap());
        assert!(r.visible_to(&[]).iter().any(|m| m.id == "meetings"));

        // 角色名清洗：空白/空串被过滤、去重排序
        assert!(r
            .set_module(
                "meetings",
                None,
                Some(vec![" admin ".into(), "".into(), "admin".into()])
            )
            .unwrap());
        let m = r.all().into_iter().find(|m| m.id == "meetings").unwrap();
        assert_eq!(m.roles, vec!["admin".to_string()]);
    }

    #[test]
    fn roles_persist_and_survives_reload() {
        let dir = TempDir::new();
        let r = registry(&dir);
        r.set_module("ai", None, Some(vec!["admin".into(), "it".into()]))
            .unwrap();

        let r2 = registry(&dir);
        let m = r2.all().into_iter().find(|m| m.id == "ai").unwrap();
        assert_eq!(m.roles, vec!["admin".to_string(), "it".to_string()]);
        assert!(r2.visible_to(&["it".into()]).iter().any(|x| x.id == "ai"));
        assert!(!r2.visible_to(&["hr".into()]).iter().any(|x| x.id == "ai"));
    }

    #[test]
    fn create_update_remove_crud() {
        let dir = TempDir::new();
        let r = registry(&dir);
        let n0 = r.all().len();

        // 新增自定义菜单
        r.create(def("crm", "客户管理", "/crm")).unwrap();
        assert_eq!(r.all().len(), n0 + 1);
        assert!(r.all().last().unwrap().id == "crm");

        // 重复 id / 重复路由 / 非法 id / 非法路由 / 空名称
        assert!(matches!(
            r.create(def("crm", "重复", "/crm2")),
            Err(ModuleStoreError::DuplicateId(_))
        ));
        assert!(matches!(
            r.create(def("crm2", "重复路由", "/crm")),
            Err(ModuleStoreError::DuplicateRoute(_))
        ));
        assert!(matches!(
            r.create(def("bad id!", "x", "/x")),
            Err(ModuleStoreError::InvalidId(_))
        ));
        assert!(matches!(
            r.create(def("ok1", "x", "crm")),
            Err(ModuleStoreError::InvalidRoute(_))
        ));
        assert!(matches!(
            r.create(def("ok2", "   ", "/ok2")),
            Err(ModuleStoreError::InvalidLabel)
        ));

        // 编辑：名称/路由/启用/说明
        r.update(
            "crm",
            ModulePatch {
                label: Some("客户资源".into()),
                route: Some("/crm-v2".into()),
                enabled: Some(false),
                description: Some("测试菜单".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let m = r.all().into_iter().find(|m| m.id == "crm").unwrap();
        assert_eq!(m.label, "客户资源");
        assert_eq!(m.route, "/crm-v2");
        assert!(!m.enabled);

        // 路由改成别人占用的 → 拒绝
        assert!(matches!(
            r.update(
                "crm",
                ModulePatch {
                    route: Some("/chat".into()),
                    ..Default::default()
                }
            ),
            Err(ModuleStoreError::DuplicateRoute(_))
        ));

        // 删除 + 持久化存活
        r.remove("crm").unwrap();
        assert_eq!(r.all().len(), n0);
        let r2 = registry(&dir);
        assert!(!r2.all().iter().any(|m| m.id == "crm"));
    }

    #[test]
    fn reorder_persists_and_validates() {
        let dir = TempDir::new();
        let r = registry(&dir);
        let ids: Vec<String> = r.all().iter().map(|m| m.id.clone()).collect();

        // 反转顺序
        let mut rev = ids.clone();
        rev.reverse();
        r.reorder(rev.clone()).unwrap();
        let now: Vec<String> = r.all().iter().map(|m| m.id.clone()).collect();
        assert_eq!(now, rev);

        // 重载后顺序存活
        let r2 = registry(&dir);
        let now2: Vec<String> = r2.all().iter().map(|m| m.id.clone()).collect();
        assert_eq!(now2, rev);

        // 缺项 / 多项 / 未知 id / 重复 → 拒绝
        let mut short = ids.clone();
        short.pop();
        assert!(matches!(r.reorder(short), Err(ModuleStoreError::BadOrder)));
        let mut unknown = ids.clone();
        unknown[0] = "ghost".into();
        assert!(matches!(
            r.reorder(unknown),
            Err(ModuleStoreError::BadOrder)
        ));
        let mut dup = ids.clone();
        dup[1] = dup[0].clone();
        assert!(matches!(r.reorder(dup), Err(ModuleStoreError::BadOrder)));
    }
}
