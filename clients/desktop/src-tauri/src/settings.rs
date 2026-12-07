//! 桌面客户端设置持久化（系统配置目录下 JSON，跨重启存活）

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// 客户端设置
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct DesktopSettings {
    /// 网关地址（如 http://127.0.0.1:8080）；空 = 未配置（显示设置页）
    pub server_url: String,
    /// IM WebSocket 地址（如 ws://127.0.0.1:8082/ws）；空 = 按网关地址推导
    pub ws_url: String,
}

/// 由网关地址推导 IM WS 地址：默认 `ws://<host>:8082/ws`，与 Web 端保持一致
/// （Web 端固定 `ws://<hostname>:8082`）。网关端口不参与推导；非常规部署请在设置页手工覆盖。
pub fn derive_ws_url(server_url: &str) -> String {
    let s = server_url.trim_end_matches('/');
    let (scheme, rest) = match s.split_once("://") {
        Some(v) => v,
        None => return String::new(),
    };
    let ws_scheme = match scheme {
        "https" => "wss",
        _ => "ws",
    };
    // rest = host:port 或 host
    let (host, _port) = match rest.rsplit_once(':') {
        Some((h, p)) if p.parse::<u16>().is_ok() => (h, p.parse::<u16>().unwrap()),
        _ => (rest, if scheme == "https" { 443 } else { 80 }),
    };
    if host.is_empty() {
        String::new()
    } else {
        format!("{ws_scheme}://{host}:8082/ws")
    }
}

/// 设置存储：路径 + 内存镜像（互斥保护）
pub struct SettingsStore {
    path: PathBuf,
    data: Mutex<DesktopSettings>,
}

impl SettingsStore {
    /// 从 path 加载（文件不存在/损坏 → 默认空设置）
    pub fn load(path: PathBuf) -> Self {
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<DesktopSettings>(&t).ok())
            .unwrap_or_default();
        Self {
            path,
            data: Mutex::new(data),
        }
    }

    pub fn get(&self) -> DesktopSettings {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// 更新服务器地址并持久化；ws_url 为空时按网关地址推导
    pub fn set_server(&self, server_url: String, ws_url: Option<String>) -> DesktopSettings {
        let derived = ws_url
            .map(|w| w.trim().to_string())
            .filter(|w| !w.is_empty())
            .unwrap_or_else(|| derive_ws_url(&server_url));
        let next = DesktopSettings {
            server_url: server_url.trim().to_string(),
            ws_url: derived,
        };
        {
            let mut guard = self.data.lock().unwrap_or_else(|e| e.into_inner());
            *guard = next.clone();
        }
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(&next) {
            let _ = std::fs::write(&self.path, text);
        }
        next
    }

    /// 默认设置文件路径（由调用方传入应用配置目录）
    pub fn default_path(config_dir: &Path) -> PathBuf {
        config_dir.join("settings.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_ws_url_rules() {
        assert_eq!(
            derive_ws_url("http://127.0.0.1:8080"),
            "ws://127.0.0.1:8082/ws"
        );
        assert_eq!(
            derive_ws_url("http://127.0.0.1:8180"),
            "ws://127.0.0.1:8082/ws"
        );
        assert_eq!(
            derive_ws_url("https://im.corp.com"),
            "wss://im.corp.com:8082/ws"
        );
        assert_eq!(derive_ws_url("http://10.0.0.5:8080/"), "ws://10.0.0.5:8082/ws");
        assert_eq!(derive_ws_url("not-a-url"), "");
    }

    #[test]
    fn settings_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "eim-desktop-settings-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = SettingsStore::default_path(&dir);

        let store = SettingsStore::load(path.clone());
        assert_eq!(store.get(), DesktopSettings::default());

        let next = store.set_server("http://127.0.0.1:8080".into(), None);
        assert_eq!(next.server_url, "http://127.0.0.1:8080");
        assert_eq!(next.ws_url, "ws://127.0.0.1:8082/ws");

        // 重新加载：持久化存活
        let store2 = SettingsStore::load(path.clone());
        assert_eq!(store2.get(), next);

        // 显式 ws_url 覆盖推导
        let next2 = store2.set_server(
            "http://127.0.0.1:8080".into(),
            Some("ws://custom:9000/ws".into()),
        );
        assert_eq!(next2.ws_url, "ws://custom:9000/ws");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_file_falls_back_to_default() {
        let dir = std::env::temp_dir().join(format!(
            "eim-desktop-bad-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, "{{{bad").unwrap();
        let store = SettingsStore::load(path);
        assert_eq!(store.get(), DesktopSettings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}