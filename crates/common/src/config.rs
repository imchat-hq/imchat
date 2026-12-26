//! 配置加载（TOML）
//!
//! 规则：配置文件可选；缺省字段用 Default 填充。
//! 生产环境敏感项（jwt.secret 等）应来自 Vault/KMS 注入，
//! 本文件仅承载结构与本地开发默认值。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

// ==================== 通用 ====================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    /// 监听地址，如 "0.0.0.0:8081"
    pub addr: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            addr: "0.0.0.0:8080".into(),
        }
    }
}

// ==================== 认证相关 ====================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct JwtConfig {
    /// HMAC 密钥（生产环境从 Vault 注入，禁止明文提交）
    pub secret: String,
    /// 会话有效期（秒），默认 8 小时
    pub ttl_secs: i64,
    /// 闲置超时（秒），默认 30 分钟（gateway 后续实现校验）
    pub idle_ttl_secs: i64,
}

impl Default for JwtConfig {
    fn default() -> Self {
        Self {
            // 仅用于本地开发；生产必须替换
            secret: "dev-only-secret-change-me".into(),
            ttl_secs: 8 * 3600,
            idle_ttl_secs: 30 * 60,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TotpConfig {
    pub enabled: bool,
    /// otpauth URI 中的发行方名称
    pub issuer: String,
    /// 时间步长（秒）
    pub step: u64,
    /// 验证码位数
    pub digits: u32,
    /// 时间窗容差（±N 个步长）
    pub window: u32,
    /// 种子加密密钥（Base64 编码的 32 字节，AES-256-GCM）。
    /// 留空 = 启动时生成随机密钥（种子不跨重启存活，仅限开发）；生产由 Vault 注入。
    pub seed_key: String,
}

impl Default for TotpConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            issuer: "EnterpriseIM".into(),
            step: 30,
            digits: 6,
            window: 1,
            seed_key: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MfaConfig {
    /// 全局 MFA 开关（关闭后登录不要求动码令）
    pub enabled: bool,
    pub totp: TotpConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LockoutConfig {
    /// 窗口内最大失败次数
    pub max_failures: u32,
    /// 失败计数窗口（秒）
    pub window_secs: u64,
    /// 触发锁定后的锁定时长（秒）
    pub lock_secs: u64,
}

impl Default for LockoutConfig {
    fn default() -> Self {
        Self {
            max_failures: 5,
            window_secs: 15 * 60,
            lock_secs: 15 * 60,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthSection {
    /// 主认证 provider："mock_ldap"（开发用）| "local"（仅本地注册账号）| "ldap" | "oidc"
    pub primary: String,
    /// 多协议并存：按顺序尝试的 provider 列表（空 = 仅 primary）。
    /// 支持 mix 例如 ["ldap", "local"]；"qr"（扫码登录）已预留，待 APP 端接入。
    #[serde(default)]
    pub providers: Vec<String>,
    pub mfa: MfaConfig,
    pub lockout: LockoutConfig,
    pub jwt: JwtConfig,
    /// 用户目录/动码令种子存储：url 留空 = 内存存储（重启丢数据）
    pub database: DatabaseConfig,
}

impl Default for AuthSection {
    fn default() -> Self {
        Self {
            primary: "mock_ldap".into(),
            providers: Vec::new(),
            mfa: MfaConfig::default(),
            lockout: LockoutConfig::default(),
            jwt: JwtConfig::default(),
            database: DatabaseConfig::default(),
        }
    }
}

/// auth-service 完整配置
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthSettings {
    pub server: ServerConfig,
    pub auth: AuthSection,
}

impl Default for AuthSettings {
    fn default() -> Self {
        Self {
            server: ServerConfig {
                addr: "0.0.0.0:8081".into(),
            },
            auth: AuthSection::default(),
        }
    }
}

impl AuthSettings {
    /// 从路径加载；文件不存在时返回默认配置
    pub fn load_or_default(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            tracing::warn!(path = %path.display(), "配置文件不存在，使用默认配置（仅限开发）");
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        let cfg: Self = toml::from_str(&text)?;
        Ok(cfg)
    }

    /// LDAP 配置路径（与 admin-service 共享同一份 data/ldap-config.json）
    pub fn ldap_config_path(&self) -> PathBuf {
        match std::env::var("EIM_LDAP_CONFIG") {
            Ok(p) if !p.trim().is_empty() => PathBuf::from(p.trim()),
            _ => PathBuf::from("data/ldap-config.json"),
        }
    }
}

// ==================== 网关 ====================

/// 上游服务地址（网关反向代理目标）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UpstreamConfig {
    /// 认证中心
    pub auth_url: String,
    /// IM 服务（REST + WebSocket）
    pub im_url: String,
    /// 文件传输服务
    pub file_url: String,
    /// AI 助手服务（LLM 网关 + RAG）
    pub ai_url: String,
    /// 管理后台服务（员工端菜单/模块清单数据源；不可用时员工端回退本地导航）
    #[serde(default = "default_admin_url")]
    pub admin_url: String,
    /// 任务服务（待办）
    #[serde(default = "default_task_url")]
    pub task_url: String,
    /// 邮件桥接服务
    #[serde(default = "default_mail_url")]
    pub mail_url: String,
    /// 会议服务（会议 CRUD + LiveKit 入会令牌）
    #[serde(default = "default_meet_url")]
    pub meet_url: String,
}

fn default_admin_url() -> String {
    "http://127.0.0.1:8090".into()
}

fn default_task_url() -> String {
    "http://127.0.0.1:8085".into()
}

fn default_mail_url() -> String {
    "http://127.0.0.1:8086".into()
}

fn default_meet_url() -> String {
    "http://127.0.0.1:8087".into()
}

fn default_config_url() -> String {
    "http://127.0.0.1:8088".into()
}

impl Default for UpstreamConfig {
    fn default() -> Self {
        Self {
            auth_url: "http://127.0.0.1:8081".into(),
            im_url: "http://127.0.0.1:8082".into(),
            file_url: "http://127.0.0.1:8083".into(),
            ai_url: "http://127.0.0.1:8084".into(),
            admin_url: default_admin_url(),
            task_url: default_task_url(),
            mail_url: default_mail_url(),
            meet_url: default_meet_url(),
        }
    }
}

impl UpstreamConfig {
    /// IM 服务的 WebSocket 地址（http:// → ws://）
    pub fn im_ws_url(&self) -> String {
        self.im_url
            .replacen("http://", "ws://", 1)
            .replacen("https://", "wss://", 1)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GatewaySettings {
    pub server: ServerConfig,
    pub jwt: JwtConfig,
    /// 无需认证的路径前缀
    pub public_paths: Vec<String>,
    /// Web 端构建产物目录（存在时网关托管 SPA；相对路径基于进程工作目录）
    pub web_dist: String,
    /// 反向代理上游
    pub upstream: UpstreamConfig,
}

impl Default for GatewaySettings {
    fn default() -> Self {
        Self {
            server: ServerConfig::default(),
            jwt: JwtConfig::default(),
            public_paths: vec![
                "/".into(),
                "/healthz".into(),
                "/metrics".into(),
                "/api/v1/auth/".into(),
                // 品牌配置：员工端登录页渲染需要，登录前可读
                "/api/v1/brand".into(),
            ],
            web_dist: "clients/web/dist".into(),
            upstream: UpstreamConfig::default(),
        }
    }
}

impl GatewaySettings {
    pub fn load_or_default(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            tracing::warn!(path = %path.display(), "配置文件不存在，使用默认配置（仅限开发）");
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }

    pub fn is_public(&self, path: &str) -> bool {
        self.public_paths.iter().any(|p| {
            // "/" 仅精确匹配首页（演示页），避免前缀匹配放行所有路径
            if p == "/" {
                path == "/"
            } else {
                path.starts_with(p.as_str())
            }
        })
    }
}

// ==================== 管理后台（admin-service） ====================

/// admin-service 上游地址（登录代理 + 监控聚合目标）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminUpstreamConfig {
    /// 认证中心（登录代理目标：管理后台经此校验账号与 admin 角色）
    pub auth_url: String,
    pub im_url: String,
    pub file_url: String,
    pub ai_url: String,
    /// 网关（监控总览包含网关自身指标）
    pub gateway_url: String,
    /// 会议服务（监控采集 + 默认服务注册）
    #[serde(default = "default_meet_url")]
    pub meet_url: String,
    /// 邮件服务（管理端「邮件账号」页：绑定状态与文件夹角色映射的代理目标）
    #[serde(default = "default_mail_url")]
    pub mail_url: String,
    /// 注册表中没有任务服务时，用于采集配置状态，不影响网关路由。
    #[serde(default = "default_task_url")]
    pub task_url: String,
    /// 统一配置中心（管理面板「配置中心」页 BFF 透传目标）
    #[serde(default = "default_config_url")]
    pub config_url: String,
    /// 安全策略只写中心，Auth 需启用同环境 SDK（EIM_APP_ID=auth）。会议仍保留本地投影。
    /// 关闭时保持旧行为：仅写本地共享文件。
    #[serde(default)]
    pub config_write_through: bool,
}

impl Default for AdminUpstreamConfig {
    fn default() -> Self {
        Self {
            auth_url: "http://127.0.0.1:8081".into(),
            im_url: "http://127.0.0.1:8082".into(),
            file_url: "http://127.0.0.1:8083".into(),
            ai_url: "http://127.0.0.1:8084".into(),
            gateway_url: "http://127.0.0.1:8080".into(),
            meet_url: default_meet_url(),
            mail_url: default_mail_url(),
            task_url: default_task_url(),
            config_url: default_config_url(),
            config_write_through: false,
        }
    }
}

/// 管理后台服务配置（config/admin.toml；缺失时用默认值，仅限开发）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminSettings {
    pub server: ServerConfig,
    /// JWT 校验配置（secret 必须与 auth-service / gateway 一致）
    pub jwt: JwtConfig,
    /// 运行时数据目录（模块开关 / 安全策略 / 邮箱配置等 JSON 持久化）
    pub data_dir: String,
    /// 管理后台前端构建产物目录（相对路径基于进程工作目录）
    pub admin_dist: String,
    /// 模块注册表基础配置（TOML）
    pub modules_config: String,
    /// 上游服务地址
    pub upstream: AdminUpstreamConfig,
    /// 内部端点令牌（能力配置分发用；通过部署配置/环境变量注入，不落库）
    ///
    /// 未配置时内部能力端点拒绝所有请求（默认安全）。
    pub internal_token: Option<String>,
}

impl Default for AdminSettings {
    fn default() -> Self {
        Self {
            server: ServerConfig {
                addr: "0.0.0.0:8090".into(),
            },
            jwt: JwtConfig::default(),
            data_dir: "data".into(),
            admin_dist: "clients/admin/dist".into(),
            modules_config: "config/modules.toml".into(),
            upstream: AdminUpstreamConfig::default(),
            internal_token: None,
        }
    }
}

impl AdminSettings {
    pub fn load_or_default(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            tracing::warn!(path = %path.display(), "配置文件不存在，使用默认配置（仅限开发）");
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }

    /// 模块开关覆盖文件路径
    pub fn modules_overrides_path(&self) -> PathBuf {
        PathBuf::from(&self.data_dir).join("modules-overrides.json")
    }

    /// 菜单清单持久化文件（唯一事实源；旧 overrides 文件仅首启迁移用）
    pub fn modules_data_path(&self) -> PathBuf {
        PathBuf::from(&self.data_dir).join("modules.json")
    }

    /// 安全策略文件路径（auth-service 登录时热加载同一文件）
    pub fn security_policy_path(&self) -> PathBuf {
        PathBuf::from(&self.data_dir).join("security-policy.json")
    }

    /// 服务实例注册表路径（扩容节点路由数据源；网关轮询读取）
    pub fn service_registry_path(&self) -> PathBuf {
        PathBuf::from(&self.data_dir).join("service-registry.json")
    }

    pub fn brand_config_path(&self) -> PathBuf {
        PathBuf::from(&self.data_dir).join("brand.json")
    }

    pub fn ldap_config_path(&self) -> PathBuf {
        PathBuf::from(&self.data_dir).join("ldap-config.json")
    }

    /// 会议服务（LiveKit）配置（管理后台可编辑；meet-service 热加载）
    pub fn meet_config_path(&self) -> PathBuf {
        PathBuf::from(&self.data_dir).join("meet-config.json")
    }

    /// 角色库（RBAC）持久化文件
    pub fn roles_path(&self) -> PathBuf {
        PathBuf::from(&self.data_dir).join("roles.json")
    }

    /// 公告主数据文件（data/announcements.json）
    pub fn announcements_path(&self) -> PathBuf {
        PathBuf::from(&self.data_dir).join("announcements.json")
    }

    /// 公告受众快照目录（data/announcements-audience/，按版本不可变）
    pub fn announcements_audience_dir(&self) -> PathBuf {
        PathBuf::from(&self.data_dir).join("announcements-audience")
    }

    /// 能力配置持久化文件（data/capabilities/<name>.json；admin 单写）
    pub fn capability_path(&self, name: &str) -> PathBuf {
        PathBuf::from(&self.data_dir)
            .join("capabilities")
            .join(format!("{name}.json"))
    }
}

// ==================== IM 服务 ====================

/// 日志中隐藏数据库密码：postgres://user:pass@host → postgres://user:***@host
pub fn redact_url(url: &str) -> String {
    match (url.find("://"), url.find('@')) {
        (Some(scheme_end), Some(at)) if at > scheme_end + 3 => {
            let scheme = &url[..scheme_end + 3];
            let rest = &url[at + 1..];
            format!("{scheme}:***@{rest}")
        }
        _ => url.to_string(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseConfig {
    /// PostgreSQL 连接串；留空 = 使用内存存储（仅限开发）
    pub url: String,
    pub max_connections: u32,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            max_connections: 10,
        }
    }
}

/// 系统通知子系统配置（默认值见文档 23 附录 B；`[notifications]` 段可覆盖）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationConfig {
    /// 已读通知保留天数
    pub retention_read_days: u64,
    /// 未读通知保留天数
    pub retention_unread_days: u64,
    /// 通知同步单页条数
    pub sync_page_size: usize,
    /// 通知同步单页最大条数
    pub sync_max_page_size: usize,
    /// 公告/大受众扇出批大小
    pub fanout_batch_size: usize,
    /// Outbox 单次抢占条数
    pub outbox_batch_size: usize,
    /// Outbox relay 轮询间隔（毫秒）
    pub outbox_poll_interval_ms: u64,
    /// sending 任务租约时长（秒）
    pub outbox_lease_seconds: u64,
    /// Outbox 最大重试次数
    pub outbox_max_attempts: u32,
    /// Outbox 最大重试退避（秒）
    pub outbox_retry_max_seconds: u64,
    /// 是否向总线/WS 发送新 kind/帧（默认关闭，全部节点升级后再打开）
    pub bus_new_kinds_enabled: bool,
    /// 会话事件默认分页大小
    pub event_page_size: usize,
    /// 会话事件最大分页大小
    pub event_max_page_size: usize,
}

impl Default for NotificationConfig {
    fn default() -> Self {
        Self {
            retention_read_days: 180,
            retention_unread_days: 365,
            sync_page_size: 100,
            sync_max_page_size: 500,
            fanout_batch_size: 500,
            outbox_batch_size: 100,
            outbox_poll_interval_ms: 100,
            outbox_lease_seconds: 60,
            outbox_max_attempts: 8,
            outbox_retry_max_seconds: 600,
            bus_new_kinds_enabled: false,
            event_page_size: 50,
            event_max_page_size: 200,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ImSettings {
    pub server: ServerConfig,
    pub jwt: JwtConfig,
    pub database: DatabaseConfig,
    /// 管理面地址（轮询能力配置：部署模式 / 消息总线；空 = 不轮询，使用默认单机配置）
    #[serde(default)]
    pub admin_url: String,
    /// 内部端点令牌（与 admin-service 的 EIM_INTERNAL_TOKEN 一致）
    #[serde(default)]
    pub internal_token: Option<String>,
    /// 系统通知子系统配置
    #[serde(default)]
    pub notifications: NotificationConfig,
}

impl Default for ImSettings {
    fn default() -> Self {
        Self {
            server: ServerConfig {
                addr: "0.0.0.0:8082".into(),
            },
            jwt: JwtConfig::default(),
            database: DatabaseConfig::default(),
            admin_url: String::new(),
            internal_token: None,
            notifications: NotificationConfig::default(),
        }
    }
}

impl ImSettings {
    pub fn load_or_default(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            tracing::warn!(path = %path.display(), "配置文件不存在，使用默认配置（仅限开发）");
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }
}

// ==================== 文件传输（file-service） ====================

/// 文件本体存放位置：本地磁盘（默认，单机/开发）或 S3 兼容对象存储（MinIO）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum StorageBackend {
    #[default]
    Disk,
    S3,
}

/// S3 兼容对象存储（MinIO）连接参数。
///
/// 仅在后端为 `s3` 时生效；密钥建议通过环境变量或配置文件权限保护，
/// 并按 `EIM_ENV=production` 的弱口令校验拒绝默认值。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct S3Config {
    /// 服务地址，如 `http://minio:9000`（含协议）
    pub endpoint: String,
    /// 区域标识，MinIO 不校验内容但签名必须一致，默认 us-east-1
    pub region: String,
    /// 桶名（需预先创建，保持私有）
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    /// MinIO 必须使用路径风格（`/bucket/key`）访问
    pub force_path_style: bool,
    /// 预签名 URL 有效期（秒），默认 900
    pub presign_ttl_secs: u64,
    /// 桶 CORS 允许的站点来源（`https://im.example.com`，可含 `*` 通配）；
    /// 留空表示不下发，沿用对象存储默认策略
    #[serde(default)]
    pub cors_origins: Vec<String>,
}

impl Default for S3Config {
    fn default() -> Self {
        Self {
            endpoint: "http://127.0.0.1:9000".into(),
            region: "us-east-1".into(),
            bucket: "eim-files".into(),
            access_key: String::new(),
            secret_key: String::new(),
            force_path_style: true,
            presign_ttl_secs: 900,
            cors_origins: Vec::new(),
        }
    }
}

impl S3Config {
    /// 必填项是否齐全（缺任一项视为未启用对象存储）
    pub fn is_configured(&self) -> bool {
        !self.endpoint.is_empty()
            && !self.bucket.is_empty()
            && !self.access_key.is_empty()
            && !self.secret_key.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FileStorageConfig {
    /// 存储根目录（blobs/ 与 meta/ 子目录；相对路径基于进程工作目录）
    pub dir: String,
    /// 单文件大小上限（MB），默认 2GB（FR-FILE-05）
    pub max_size_mb: u64,
    /// 允许任意文件类型：true 时跳过扩展名黑名单与魔数校验（内部可信环境）
    /// 需要恢复安全校验时设为 false，并配合 blocked_exts 使用
    pub allow_any_file_type: bool,
    /// 禁止上传的扩展名（仅在 allow_any_file_type = false 时生效）
    pub blocked_exts: Vec<String>,
    /// 分片大小（MB），1-16，默认 5
    pub chunk_size_mb: u64,
    /// 超过该大小（MB）的文件走分片上传，默认 8
    pub chunk_threshold_mb: u64,
    /// 分片上传并发数，1-8，默认 3
    pub max_concurrency: u32,
    /// 分片会话有效期（小时），1-168，默认 24
    pub upload_ttl_hours: u64,
    /// 下载票据有效期（秒），30-3600，默认 300
    pub download_ticket_ttl_secs: u64,
    /// 文件本体存放位置：disk（默认）或 s3（MinIO 预签名直传）
    pub backend: StorageBackend,
    /// 是否允许客户端拿到预签名 URL 直传（仅 backend = s3 生效）；false 时仍经服务端中转
    pub direct_upload: bool,
    /// S3 兼容对象存储参数
    pub s3: S3Config,
}

impl Default for FileStorageConfig {
    fn default() -> Self {
        Self {
            dir: "data/files".into(),
            max_size_mb: 2048,
            // 内部 IM 场景默认不限制文件类型；对公网开放时建议改为 false
            allow_any_file_type: true,
            blocked_exts: vec![
                "exe".into(),
                "dll".into(),
                "so".into(),
                "dylib".into(),
                "bat".into(),
                "cmd".into(),
                "com".into(),
                "scr".into(),
                "msi".into(),
                "msp".into(),
                "vbs".into(),
                "vbe".into(),
                "wsf".into(),
                "wsh".into(),
                "jse".into(),
                "ps1".into(),
                "psm1".into(),
                "lnk".into(),
                "jar".into(),
                "apk".into(),
            ],
            chunk_size_mb: 5,
            chunk_threshold_mb: 8,
            max_concurrency: 3,
            upload_ttl_hours: 24,
            download_ticket_ttl_secs: 300,
            backend: StorageBackend::Disk,
            direct_upload: false,
            s3: S3Config::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FileSettings {
    pub server: ServerConfig,
    pub jwt: JwtConfig,
    pub storage: FileStorageConfig,
}

impl Default for FileSettings {
    fn default() -> Self {
        Self {
            server: ServerConfig {
                addr: "0.0.0.0:8083".into(),
            },
            jwt: JwtConfig::default(),
            storage: FileStorageConfig::default(),
        }
    }
}

impl FileSettings {
    pub fn load_or_default(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            tracing::warn!(path = %path.display(), "配置文件不存在，使用默认配置（仅限开发）");
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }
}

// ==================== 任务服务（task-service · 待办） ====================

/// task-service 配置（config/task.toml；缺失时用默认值，仅限开发）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskSettings {
    pub server: ServerConfig,
    pub jwt: JwtConfig,
    pub database: DatabaseConfig,
}

impl Default for TaskSettings {
    fn default() -> Self {
        Self {
            server: ServerConfig {
                addr: "0.0.0.0:8085".into(),
            },
            jwt: JwtConfig::default(),
            database: DatabaseConfig::default(),
        }
    }
}

impl TaskSettings {
    pub fn load_or_default(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            tracing::warn!(path = %path.display(), "配置文件不存在，使用默认配置（仅限开发）");
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }
}

// ==================== 邮件桥接（mail-service） ====================

/// 企业邮箱服务器配置（IMAP 收 / SMTP 发）。
/// imap_host 留空 = 演示邮箱模式（DemoProvider，内存种子数据，仅限开发联调）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MailServerConfig {
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_user: String,
    pub imap_pass: String,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_user: String,
    pub smtp_pass: String,
    /// SMTP 发件人显示名
    pub from_name: String,
    pub use_tls: bool,
}

impl Default for MailServerConfig {
    fn default() -> Self {
        Self {
            imap_host: String::new(),
            imap_port: 993,
            imap_user: String::new(),
            imap_pass: String::new(),
            smtp_host: String::new(),
            smtp_port: 465,
            smtp_user: String::new(),
            smtp_pass: String::new(),
            from_name: "企业助手".into(),
            use_tls: true,
        }
    }
}

impl MailServerConfig {
    /// 是否配置了真实邮箱服务器（否则走演示模式）
    pub fn is_configured(&self) -> bool {
        !self.imap_host.is_empty() && !self.smtp_host.is_empty()
    }
}

/// mail-service 配置（config/mail.toml；缺失时用默认值）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MailSettings {
    pub server: ServerConfig,
    pub jwt: JwtConfig,
    /// 邮箱账号凭据库；留空 = 演示邮箱（仅限本地联调）
    pub database: DatabaseConfig,
    /// 旧版全局企业邮箱配置（已废弃，仅为向后兼容保留）
    pub mail: MailServerConfig,
}

impl Default for MailSettings {
    fn default() -> Self {
        Self {
            server: ServerConfig {
                addr: "0.0.0.0:8086".into(),
            },
            jwt: JwtConfig::default(),
            database: DatabaseConfig::default(),
            mail: MailServerConfig::default(),
        }
    }
}

impl MailSettings {
    pub fn load_or_default(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            tracing::warn!(path = %path.display(), "配置文件不存在，使用默认配置（仅限开发）");
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }
}

// ==================== 会议服务（meet-service · LiveKit） ====================

/// LiveKit 接入配置。
///
/// `url` 是客户端连接地址（ws/wss）；服务端管理接口（DeleteRoom 等）
/// 由 `http_url()` 自动把 ws→http / wss→https。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveKitConfig {
    /// 客户端信令地址，如 ws://127.0.0.1:7880 或 wss://livekit.example.com
    pub url: String,
    /// API Key（与 LiveKit 服务端 keys 配置一致）
    pub api_key: String,
    /// API Secret（生产从 Vault/环境变量注入，禁止明文提交）
    pub api_secret: String,
    /// 入会令牌有效期（秒）
    pub token_ttl_secs: i64,
    /// 默认是否允许发布屏幕共享源（host 模式下由令牌层再次收敛）
    pub allow_screen_share: bool,
}

impl Default for LiveKitConfig {
    fn default() -> Self {
        Self {
            // 仅用于本地开发；与 deploy/livekit/livekit.yaml 保持一致
            url: "ws://127.0.0.1:7880".into(),
            api_key: "devkey".into(),
            api_secret: "devsecret".into(),
            token_ttl_secs: 3600,
            allow_screen_share: true,
        }
    }
}

impl LiveKitConfig {
    /// 是否具备签发令牌的必要配置
    pub fn is_configured(&self) -> bool {
        !self.api_key.trim().is_empty() && !self.api_secret.trim().is_empty()
    }

    /// 服务端管理接口基地址（ws:// → http://，wss:// → https://）
    pub fn http_url(&self) -> String {
        self.url
            .replacen("ws://", "http://", 1)
            .replacen("wss://", "https://", 1)
    }
}

/// meet-service 配置（config/meet.toml；缺失时用默认值，仅限开发）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MeetSettings {
    pub server: ServerConfig,
    pub jwt: JwtConfig,
    pub database: DatabaseConfig,
    pub livekit: LiveKitConfig,
}

impl Default for MeetSettings {
    fn default() -> Self {
        Self {
            server: ServerConfig {
                addr: "0.0.0.0:8087".into(),
            },
            jwt: JwtConfig::default(),
            database: DatabaseConfig::default(),
            livekit: LiveKitConfig::default(),
        }
    }
}

impl MeetSettings {
    pub fn load_or_default(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            tracing::warn!(path = %path.display(), "配置文件不存在，使用默认配置（仅限开发）");
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }
}

// ==================== AI 助手（LLM 网关 + RAG） ====================

/// LLM 后端配置（FR-AI-06：OpenAI 兼容协议，可指向 vLLM / Ollama / 企业 API）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    /// 是否启用真实 LLM。false 或后端不可达时降级为"摘录式回答"
    /// （直接组织检索到的原文块作答，仍带引用；供开发与测试使用）
    pub enabled: bool,
    /// OpenAI 兼容 API 基地址，如 http://127.0.0.1:11434/v1（Ollama）、vLLM 或企业网关
    pub base_url: String,
    /// API Key（私有化部署可为空）
    pub api_key: String,
    /// 对话模型名
    pub model: String,
    /// 向量化服务地址（OpenAI 兼容 /embeddings）；空字符串 = 使用内置哈希向量（开发）
    pub embed_base_url: String,
    /// 向量化模型名
    pub embed_model: String,
    /// 哈希向量维度（仅 embed_base_url 为空时使用）
    pub embed_dims: usize,
    /// 单次 LLM 调用超时（秒）
    pub timeout_secs: u64,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: "http://127.0.0.1:11434/v1".into(),
            api_key: String::new(),
            model: "qwen2.5:7b".into(),
            embed_base_url: String::new(),
            embed_model: "bge-m3".into(),
            embed_dims: 512,
            timeout_secs: 60,
        }
    }
}

/// 知识库配置（FR-AI-01）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct KbConfig {
    /// 知识库存储根目录（docs/ 原文副本，chunks/ 分块+向量 sidecar）
    pub dir: String,
    /// 每块目标字符数
    pub chunk_size: usize,
    /// 相邻块重叠字符数（语义连贯）
    pub chunk_overlap: usize,
    /// 单文档大小上限（MB）
    pub max_doc_mb: u64,
    /// 检索返回块数上限
    pub top_k: usize,
}

impl Default for KbConfig {
    fn default() -> Self {
        Self {
            dir: "data/kb".into(),
            chunk_size: 500,
            chunk_overlap: 80,
            max_doc_mb: 32,
            top_k: 5,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
    pub server: ServerConfig,
    pub jwt: JwtConfig,
    pub llm: LlmConfig,
    pub kb: KbConfig,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            server: ServerConfig {
                addr: "0.0.0.0:8084".into(),
            },
            jwt: JwtConfig::default(),
            llm: LlmConfig::default(),
            kb: KbConfig::default(),
        }
    }
}

impl AiSettings {
    pub fn load_or_default(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            tracing::warn!(path = %path.display(), "配置文件不存在，使用默认配置（仅限开发）");
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }
}

// ==================== 模块注册表（服务端驱动的导航/功能开关） ====================

/// 单个功能模块定义（前端导航栏按此渲染：未启用模块完全不下发）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModuleDef {
    /// 稳定标识（前端用户偏好、管理端开关均按 id 绑定）
    pub id: String,
    /// 显示名
    pub label: String,
    /// 图标名（前端 Icons.tsx 注册表，不带 i- 前缀）
    pub icon: String,
    /// 前端路由
    pub route: String,
    /// 是否启用（false = 前端完全不显示；开发完成后置 true）
    pub enabled: bool,
    /// 前端是否已实现（false = 仅占位页；管理端展示用）
    #[serde(default = "default_module_ready")]
    pub ready: bool,
    /// 模块说明（管理端展示用）
    #[serde(default)]
    pub description: String,
    /// 可见角色分组：空 = 全体登录用户可见；非空 = 仅拥有其中任一角色的用户可见。
    /// 管理端（独立管理系统）按分组配置，员工端导航按此过滤。
    #[serde(default)]
    pub roles: Vec<String>,
}

fn default_module_ready() -> bool {
    false
}

/// 默认模块清单（反映当前开发状态：已开发模块启用，占位模块停用）。
/// 部署方可用 config/modules.toml 覆盖。
pub fn default_modules() -> Vec<ModuleDef> {
    vec![
        ModuleDef {
            id: "chat".into(),
            label: "消息".into(),
            icon: "msg".into(),
            route: "/chat".into(),
            enabled: true,
            ready: true,
            description: "单聊 / 群聊 / 文件传输".into(),
            roles: vec![],
        },
        ModuleDef {
            id: "contacts".into(),
            label: "通讯录".into(),
            icon: "users".into(),
            route: "/contacts".into(),
            enabled: true,
            ready: true,
            description: "组织目录与部门".into(),
            roles: vec![],
        },
        ModuleDef {
            id: "ai".into(),
            label: "AI 助手".into(),
            icon: "ai".into(),
            route: "/ai".into(),
            enabled: true,
            ready: true,
            description: "企业知识库 RAG 问答（引用溯源 + 部门权限）".into(),
            roles: vec![],
        },
        ModuleDef {
            id: "files".into(),
            label: "文件".into(),
            icon: "folder".into(),
            route: "/files".into(),
            enabled: true,
            ready: true,
            description: "我的文件：上传列表 / 搜索 / 下载（聊天内文件传输已可用）".into(),
            roles: vec![],
        },
        ModuleDef {
            id: "mail".into(),
            label: "邮件".into(),
            icon: "mail".into(),
            route: "/mail".into(),
            enabled: true,
            ready: true,
            description: "邮件集成：按用户绑定 IMAP/SMTP 企业邮箱（未绑定时为演示邮箱）".into(),
            roles: vec![],
        },
        ModuleDef {
            id: "todos".into(),
            label: "待办".into(),
            icon: "todo".into(),
            route: "/todos".into(),
            enabled: true,
            ready: true,
            description: "个人与团队任务清单（指派 / 优先级 / 截止时间）".into(),
            roles: vec![],
        },
        ModuleDef {
            id: "meetings".into(),
            label: "会议".into(),
            icon: "video".into(),
            route: "/meetings".into(),
            enabled: true,
            ready: true,
            description: "LiveKit 音视频会议".into(),
            roles: vec![],
        },
        ModuleDef {
            id: "toolbox".into(),
            label: "工具箱".into(),
            icon: "toolbox".into(),
            route: "/toolbox".into(),
            enabled: false,
            ready: false,
            description: "企业内部应用统一入口（M3）".into(),
            roles: vec![],
        },
    ]
}

/// 模块注册表配置（config/modules.toml；数组顺序即导航顺序）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ModulesSettings {
    pub modules: Vec<ModuleDef>,
}

impl Default for ModulesSettings {
    fn default() -> Self {
        Self {
            modules: default_modules(),
        }
    }
}

impl ModulesSettings {
    /// 从路径加载；文件不存在或解析失败时回退默认清单（不阻断启动）
    pub fn load_or_default(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            tracing::warn!(path = %path.display(), "模块配置不存在，使用默认清单");
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        match toml::from_str::<Self>(&text) {
            Ok(cfg) if !cfg.modules.is_empty() => Ok(cfg),
            Ok(_) => {
                tracing::warn!("模块配置为空，使用默认清单");
                Ok(Self::default())
            }
            Err(e) => {
                tracing::warn!("模块配置解析失败（{e}），使用默认清单");
                Ok(Self::default())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_are_sane() {
        let s = AuthSettings::default();
        assert_eq!(s.auth.jwt.ttl_secs, 8 * 3600);
        assert_eq!(s.auth.lockout.max_failures, 5);
        assert_eq!(s.auth.mfa.totp.step, 30);

        let g = GatewaySettings::default();
        assert!(g.is_public("/healthz"));
        assert!(g.is_public("/api/v1/auth/login"));
        assert!(g.is_public("/"), "演示页首页应公开");
        assert!(!g.is_public("/anything-else"), "/ 不应前缀放行其他路径");
        assert!(!g.is_public("/api/v1/me"));
    }

    #[test]
    fn partial_toml_fills_defaults() {
        let text = r#"
[auth.mfa]
enabled = true
"#;
        let cfg: AuthSettings = toml::from_str(text).unwrap();
        assert!(cfg.auth.mfa.enabled);
        // 未指定的字段走 Default
        assert_eq!(cfg.auth.mfa.totp.digits, 6);
        assert_eq!(cfg.server.addr, "0.0.0.0:8081"); // AuthSettings 默认端口
    }

    #[test]
    fn load_missing_file_returns_default() {
        let cfg = AuthSettings::load_or_default("/nonexistent/path.toml").unwrap();
        assert_eq!(cfg.auth.primary, "mock_ldap");
    }

    #[test]
    fn load_existing_files() {
        let dir = std::env::temp_dir().join("eim-config-test");
        std::fs::create_dir_all(&dir).unwrap();

        let auth_path = dir.join("auth.toml");
        std::fs::write(
            &auth_path,
            "[server]\naddr = \"127.0.0.1:9999\"\n\n[auth.mfa]\nenabled = true\n",
        )
        .unwrap();
        let cfg = AuthSettings::load_or_default(&auth_path).unwrap();
        assert_eq!(cfg.server.addr, "127.0.0.1:9999");
        assert!(cfg.auth.mfa.enabled);

        let gw_path = dir.join("gateway.toml");
        std::fs::write(&gw_path, "[server]\naddr = \"0.0.0.0:7777\"\n").unwrap();
        let gw = GatewaySettings::load_or_default(&gw_path).unwrap();
        assert_eq!(gw.server.addr, "0.0.0.0:7777");
        // 未指定走默认
        assert_eq!(gw.jwt.ttl_secs, 8 * 3600);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn notification_config_defaults_and_override() {
        let n = NotificationConfig::default();
        assert_eq!(n.retention_read_days, 180);
        assert_eq!(n.retention_unread_days, 365);
        assert_eq!(n.outbox_poll_interval_ms, 100);
        assert_eq!(n.outbox_lease_seconds, 60);
        assert_eq!(n.outbox_max_attempts, 8);
        assert!(!n.bus_new_kinds_enabled);
        assert_eq!(n.event_page_size, 50);
        assert_eq!(n.event_max_page_size, 200);

        let cfg: ImSettings =
            toml::from_str("[notifications]\nbus_new_kinds_enabled = true\n").unwrap();
        assert!(cfg.notifications.bus_new_kinds_enabled);
        assert_eq!(cfg.notifications.retention_read_days, 180);
        assert_eq!(cfg.notifications.outbox_lease_seconds, 60);
    }

    #[test]
    fn load_invalid_toml_errors() {
        let dir = std::env::temp_dir().join("eim-config-test-bad");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bad.toml");
        std::fs::write(&path, "this is not valid toml [[[ ").unwrap();
        assert!(AuthSettings::load_or_default(&path).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
