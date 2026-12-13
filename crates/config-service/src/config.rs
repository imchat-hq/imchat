//! 配置中心自身配置（bootstrap 级，只能来自 TOML/环境变量，不进中心）。
//! EIM_CONFIG_SERVICE_CONFIG 指定路径，默认 config/config-service.toml。

use common::config::{DatabaseConfig, JwtConfig, ServerConfig};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigSettings {
    pub server: ServerConfig,
    /// 与 auth-service / gateway 共享签发密钥（管理 API 校验 JWT）
    pub jwt: JwtConfig,
    /// url 留空 = 内存存储 + 落盘单文件（仅限开发/单机）
    pub database: DatabaseConfig,
    pub data_dir: String,
    /// 内部令牌（优先 EIM_INTERNAL_TOKEN 环境变量）；未配置则内部端点拒绝所有请求
    pub internal_token: Option<String>,
    /// 应用清单种子文件；缺失时用内置清单
    pub apps_config: String,
}

impl Default for ConfigSettings {
    fn default() -> Self {
        Self {
            server: ServerConfig {
                addr: "0.0.0.0:8088".into(),
            },
            jwt: JwtConfig::default(),
            database: DatabaseConfig::default(),
            data_dir: "data".into(),
            internal_token: None,
            apps_config: "config/apps.toml".into(),
        }
    }
}

impl ConfigSettings {
    pub fn load_or_default(path: impl AsRef<std::path::Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            tracing::warn!(path = %path.display(), "配置文件不存在，使用默认配置（仅限开发）");
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }

    pub fn mem_store_path(&self) -> std::path::PathBuf {
        std::path::Path::new(&self.data_dir).join("config-center.json")
    }
}

/// 应用清单文件结构：[[apps]] app_id/name/description/enabled
#[derive(Debug, Default, Deserialize)]
pub struct AppsFile {
    #[serde(default)]
    pub apps: Vec<crate::domain::AppDef>,
}

pub fn load_apps_seed(path: &str) -> Vec<crate::domain::AppDef> {
    match std::fs::read_to_string(path) {
        Ok(text) => match toml::from_str::<AppsFile>(&text) {
            Ok(f) if !f.apps.is_empty() => f.apps,
            Ok(_) => {
                tracing::warn!("应用清单为空，使用内置清单");
                crate::domain::default_apps()
            }
            Err(e) => {
                tracing::warn!("应用清单解析失败（{e}），使用内置清单");
                crate::domain::default_apps()
            }
        },
        Err(_) => crate::domain::default_apps(),
    }
}
